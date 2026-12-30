//! 增量日志文件读取器：兼容 UTF-16LE（带/不带 BOM）与 UTF-8。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// 解码 EVE 日志文件字节（自动检测 UTF-16LE / UTF-16BE / UTF-8）。
pub fn decode_log_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (cow, _, _) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        return cow.into_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (cow, _, _) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        return cow.into_owned();
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    // 启发式检测无 BOM 的 UTF-16LE（偶数位含大量 ASCII 字符，奇数位为 0）
    let sample = &bytes[..bytes.len().min(64)];
    if sample.len() >= 8 {
        let zero_odds = sample
            .iter()
            .skip(1)
            .step_by(2)
            .filter(|&&b| b == 0)
            .count();
        if zero_odds * 2 >= sample.len() / 2 {
            let (cow, _, _) = encoding_rs::UTF_16LE.decode(bytes);
            return cow.into_owned();
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// 读取文件自 `offset` 起的新增完整行，并返回新的字节偏移量。
pub fn read_new_lines(path: &Path, offset: u64, is_utf16_le: bool) -> (Vec<String>, u64) {
    let Ok(mut file) = File::open(path) else {
        return (Vec::new(), offset);
    };
    let Ok(meta) = file.metadata() else {
        return (Vec::new(), offset);
    };
    let file_len = meta.len();
    if file_len <= offset {
        return (Vec::new(), offset);
    }
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return (Vec::new(), offset);
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return (Vec::new(), offset);
    }

    let decoded = if is_utf16_le {
        let (cow, _, _) = encoding_rs::UTF_16LE.decode(&buf);
        cow.into_owned()
    } else {
        decode_log_bytes(&buf)
    };

    // 若结尾没有换行符，保留末尾不完整行等待下次补齐
    let mut consumed = buf.len() as u64;
    let text = if let Some(last_nl) = decoded.rfind('\n') {
        let trailing = &decoded[last_nl + 1..];
        let trailing_bytes = if is_utf16_le {
            (trailing.encode_utf16().count() * 2) as u64
        } else {
            trailing.len() as u64
        };
        consumed = consumed.saturating_sub(trailing_bytes);
        &decoded[..last_nl + 1]
    } else {
        return (Vec::new(), offset);
    };

    let lines = text
        .lines()
        .map(|l| l.trim_end_matches('\r').to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    (lines, offset + consumed)
}

/// 探测文件头是否为 UTF-16LE（用于增量追加解码对齐）。
pub fn detect_utf16_le(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut head = [0u8; 64];
    let n = file.read(&mut head).unwrap_or(0);
    let sample = &head[..n];
    if sample.starts_with(&[0xFF, 0xFE]) {
        return true;
    }
    if sample.len() >= 8 {
        let zero_odds = sample
            .iter()
            .skip(1)
            .step_by(2)
            .filter(|&&b| b == 0)
            .count();
        return zero_odds * 2 >= sample.len() / 2;
    }
    false
}
