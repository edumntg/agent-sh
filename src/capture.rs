//! Stream the spool files into the durable log. Keep a bounded preview even
//! when a child writes millions of lines or one line with no delimiters.
use crate::distill::{clean_output, is_diagnostic_line};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const WINDOW: usize = 64 * 1024;

#[derive(Default)]
pub(crate) struct Preview {
    pub text: String,
    pub bytes: usize,
    pub sampled: bool,
    diagnostics: String,
    following: usize,
    tail: VecDeque<String>,
    tail_bytes: usize,
}

impl Preview {
    fn push(&mut self, line: String, raw: bool) {
        if raw || self.text.len() < WINDOW {
            self.text.push_str(&line);
            return;
        }
        if self.diagnostics.len() < WINDOW {
            if is_diagnostic_line(&line) {
                self.following = 6;
            }
            if self.following > 0 {
                self.following -= 1;
                self.diagnostics.push_str(&line);
            }
        }
        self.tail_bytes += line.len();
        self.tail.push_back(line);
        while self.tail.len() > 1 && self.tail_bytes > WINDOW {
            self.tail_bytes -= self.tail.pop_front().unwrap().len();
            self.sampled = true;
        }
    }
}

pub(crate) fn capture(files: [File; 2], path: &Path, raw: bool) -> io::Result<Preview> {
    let mut log = BufWriter::new(
        File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?,
    );
    let mut preview = Preview::default();
    let mut buffer = Vec::with_capacity(8192);
    let mut needs_separator = false;
    for mut file in files {
        let size = file.metadata()?.len();
        if size == 0 {
            continue;
        }
        file.rewind()?;
        if needs_separator {
            log.write_all(b"\n")?;
            preview.push("\n".to_owned(), raw);
        }
        preview.bytes = preview.bytes.saturating_add(size as usize);
        let mut reader = BufReader::new(file.take(size));
        loop {
            buffer.clear();
            if reader
                .by_ref()
                .take(WINDOW as u64)
                .read_until(b'\n', &mut buffer)?
                == 0
            {
                break;
            }
            // Avoid cutting a multibyte code point at the window boundary.
            if buffer.len() == WINDOW {
                for _ in 0..3 {
                    if !matches!(reader.fill_buf()?.first(), Some(0x80..=0xbf)) {
                        break;
                    }
                    buffer.push(reader.fill_buf()?[0]);
                    reader.consume(1);
                }
            }
            let line = clean_output(&String::from_utf8_lossy(&buffer));
            if !line.is_empty() {
                needs_separator = !line.ends_with('\n');
                log.write_all(line.as_bytes())?;
                preview.push(line, raw);
            }
        }
    }
    log.flush()?;
    if preview.sampled {
        preview.text.push('\n');
        preview.text.push_str(&preview.diagnostics);
        preview.text.push('\n');
    }
    for line in preview.tail.drain(..) {
        preview.text.push_str(&line);
    }
    Ok(preview)
}
