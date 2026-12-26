//! 最小 PNG 編碼器（8 位元 RGB），供 `--screenshot` 截圖模式把畫面存成 PNG。
//!
//! 只用到已經相依的 `flate2` 做 zlib 壓縮，不另外引入影像函式庫。

use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::Write;

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// 將 `width × height` 的 RGB8 像素（每像素 3 bytes、由上到下、由左到右）編成 PNG。
///
/// 像素長度不足時以黑色補齊，因此不會因為尺寸不合而 panic。
pub fn encode_rgb(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    let stride = width as usize * 3;
    let mut raw = Vec::with_capacity((stride + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0); // 每條掃描線開頭的濾鏡類型：0 = None
        let start = y * stride;
        let row = rgb.get(start..start + stride).unwrap_or(&[]);
        raw.extend_from_slice(row);
        raw.resize(raw.len() + stride - row.len(), 0);
    }

    let mut out = Vec::new();
    out.extend_from_slice(&SIGNATURE);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    // 位元深度 8、色彩類型 2（RGB）、壓縮 0、濾鏡 0、不交錯。
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    write_chunk(&mut out, *b"IHDR", &ihdr);

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    let _ = encoder.write_all(&raw);
    let compressed = encoder.finish().unwrap_or_default();
    write_chunk(&mut out, *b"IDAT", &compressed);

    write_chunk(&mut out, *b"IEND", &[]);
    out
}

/// 寫出一個 PNG 區塊：長度（4 bytes）、類型（4 bytes）、資料、CRC32（4 bytes）。
fn write_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(&kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

/// 標準 PNG／zlib 使用的 CRC-32（多項式 `0xEDB8_8320`）。
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::ZlibDecoder;
    use std::io::Read;

    #[test]
    fn crc32_matches_standard_check_values() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    fn read_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn encode_rgb_writes_valid_png_with_expected_pixels() {
        // 2×2：左上紅、右上綠、左下藍、右下白。
        let pixels: [u8; 12] = [
            255, 0, 0, 0, 255, 0, // 第一列
            0, 0, 255, 255, 255, 255, // 第二列
        ];
        let png = encode_rgb(2, 2, &pixels);
        assert_eq!(&png[..8], &SIGNATURE[..]);

        // 依序走訪區塊、驗證每個區塊的 CRC，並收集 IHDR 與 IDAT。
        let mut offset = 8;
        let mut ihdr = Vec::new();
        let mut idat = Vec::new();
        let mut kinds = Vec::new();
        while offset + 12 <= png.len() {
            let len = read_u32(&png, offset) as usize;
            let kind = &png[offset + 4..offset + 8];
            let data = &png[offset + 8..offset + 8 + len];
            let crc = read_u32(&png, offset + 8 + len);
            assert_eq!(crc, crc32(&png[offset + 4..offset + 8 + len]));
            kinds.push(String::from_utf8_lossy(kind).into_owned());
            match kind {
                b"IHDR" => ihdr.extend_from_slice(data),
                b"IDAT" => idat.extend_from_slice(data),
                _ => {}
            }
            offset += 12 + len;
        }
        assert_eq!(offset, png.len());
        assert_eq!(kinds, ["IHDR", "IDAT", "IEND"]);

        assert_eq!(ihdr.len(), 13);
        assert_eq!(read_u32(&ihdr, 0), 2);
        assert_eq!(read_u32(&ihdr, 4), 2);
        assert_eq!(&ihdr[8..], &[8u8, 2, 0, 0, 0][..]);

        let mut raw = Vec::new();
        ZlibDecoder::new(idat.as_slice())
            .read_to_end(&mut raw)
            .unwrap();
        let mut expected = vec![0];
        expected.extend_from_slice(&pixels[..6]);
        expected.push(0);
        expected.extend_from_slice(&pixels[6..]);
        assert_eq!(raw, expected);
    }

    #[test]
    fn encode_rgb_pads_short_input_and_allows_zero_height() {
        let png = encode_rgb(1, 1, &[10, 20]);
        assert_eq!(&png[..8], &SIGNATURE[..]);
        // 只有 IEND 的 PNG（0×0）也要有完整結構。
        let empty = encode_rgb(0, 0, &[]);
        assert_eq!(&empty[..8], &SIGNATURE[..]);
        assert!(empty.len() > 8);
    }
}
