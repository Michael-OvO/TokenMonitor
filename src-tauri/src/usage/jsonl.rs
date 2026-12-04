use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};

const TAIL_BYTES: u64 = 16 * 1024;

/// Find the last matching JSONL record. Usually only the tail is needed. If
/// it starts mid-record, never parse that fragment (even if it looks valid).
/// On a miss, stream the full file so oversized records are not lost.
pub(crate) fn last_matching<T>(
    mut file: impl Read + Seek,
    parse: impl Fn(&str) -> Option<T>,
) -> io::Result<Option<T>> {
    let end = file.seek(SeekFrom::End(0))?;
    let start = end.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut tail = vec![0; (end - start) as usize];
    file.read_exact(&mut tail)?;
    let lines = if start == 0 {
        &tail[..]
    } else {
        tail.iter()
            .position(|&b| b == b'\n')
            .map_or(&[][..], |i| &tail[i + 1..])
    };
    let decode = |line: &[u8]| std::str::from_utf8(line).ok().and_then(&parse);
    let found = lines.rsplit(|&b| b == b'\n').find_map(decode);
    if found.is_some() || start == 0 {
        return Ok(found);
    }

    file.rewind()?;
    let mut reader = BufReader::new(file.take(end));
    let mut line = Vec::new();
    let mut last = None;
    while reader.read_until(b'\n', &mut line)? != 0 {
        if let Some(value) = decode(&line) {
            last = Some(value);
        }
        line.clear();
    }
    Ok(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn ignores_a_parseable_cut_fragment_and_handles_long_or_unterminated_lines() {
        let parse = |s: &str| s.trim().strip_prefix("ok:").map(str::to_owned);
        let pad = "x".repeat(TAIL_BYTES as usize - "ok:fake\n".len());
        let log = format!("ok:first\r\ninvalidok:fake\n{pad}");
        assert_eq!(
            last_matching(Cursor::new(log), parse).unwrap().as_deref(),
            Some("first")
        );
        let value = "y".repeat(TAIL_BYTES as usize + 1);
        let log = format!("ok:first\nok:{value}");
        assert_eq!(last_matching(Cursor::new(log), parse).unwrap(), Some(value));
    }
}
