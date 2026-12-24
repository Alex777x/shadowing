use std::f32::consts::TAU;

/// Render the Shadowing app icon (macOS squircle with dual cyan/emerald intonation waves).
pub fn render_app_icon_rgba(size: u32) -> Vec<u8> {
    let s = size as usize;
    let mut rgba = vec![0_u8; s * s * 4];
    if s == 0 {
        return rgba;
    }

    let inv = 1.0 / (size as f32);
    // Superellipse (n=4.6) inside padded bounds for a native macOS Dock silhouette.
    let pad_scale = 1.0 / 0.86;
    let n_exp = 4.6_f32;

    for py in 0..s {
        for px in 0..s {
            let u = (px as f32 + 0.5) * inv;
            let v = (py as f32 + 0.5) * inv;

            // Normalized coordinates centered at (0, 0) in [-1, 1] scaled for macOS margin.
            let nx = (u - 0.5) * 2.0 * pad_scale;
            let ny = (v - 0.5) * 2.0 * pad_scale;
            let ax = nx.abs();
            let ay = ny.abs();
            let squircle = (ax.powf(n_exp) + ay.powf(n_exp)).powf(1.0 / n_exp);

            // Smooth anti-aliased alpha edge.
            let aa = 2.0 * inv * pad_scale * 1.4;
            let mask = smoothstep(1.0 + aa, 1.0 - aa, squircle);
            if mask <= 0.001 {
                continue;
            }

            // Deep midnight-slate gradient with subtle radial cyan-emerald glow.
            let grad_t = (v * 0.85 + u * 0.15).clamp(0.0, 1.0);
            let mut r = lerp(11.0, 21.0, grad_t);
            let mut g = lerp(18.0, 34.0, grad_t);
            let mut b = lerp(34.0, 58.0, grad_t);

            let dx = u - 0.5;
            let dy = v - 0.48;
            let dist = (dx * dx + dy * dy).sqrt();
            let glow = (1.0 - (dist / 0.46)).clamp(0.0, 1.0).powi(2);
            r += glow * 10.0;
            g += glow * 44.0;
            b += glow * 64.0;

            // Subtle glass inner rim near the squircle border.
            let rim = smoothstep(0.90, 0.96, squircle) * smoothstep(1.0, 0.965, squircle);
            let rim_top = (1.0 - v).clamp(0.15, 1.0);
            r += rim * 95.0 * rim_top;
            g += rim * 145.0 * rim_top;
            b += rim * 190.0 * rim_top;

            // Subtle vertical equalizer bars behind the pitch ribbons.
            let bar_region = (u - 0.5).abs() < 0.30;
            if bar_region {
                let bar_spacing = 0.055_f32;
                let bar_idx = ((u - 0.5) / bar_spacing).round();
                let bar_cx = 0.5 + bar_idx * bar_spacing;
                let bar_half_w = 0.011_f32;
                let bx = smoothstep(bar_half_w + 0.004, bar_half_w - 0.002, (u - bar_cx).abs());
                let envelope = (1.0 - ((bar_cx - 0.5).abs() / 0.30)).clamp(0.0, 1.0);
                let bar_h = 0.04 + 0.16 * envelope * (0.55 + 0.45 * (bar_idx * 1.9).cos().abs());
                let by = smoothstep(bar_h + 0.006, bar_h - 0.004, (v - 0.5).abs());
                let ba = bx * by * 0.22;
                r = lerp(r, 148.0, ba);
                g = lerp(g, 197.0, ba);
                b = lerp(b, 240.0, ba);
            }

            // Dual glowing pitch/intonation ribbons inside [0.16, 0.84].
            let wave_env = smoothstep(0.14, 0.26, u) * smoothstep(0.86, 0.74, u);
            if wave_env > 0.001 {
                let x_norm = (u - 0.18) / 0.64;

                // Native voice contour (cyan #38BDF8).
                let y_native = 0.50 - 0.15 * (TAU * x_norm * 1.15 - 0.35).sin() * wave_env
                    + 0.03 * (TAU * x_norm * 2.3).cos() * wave_env;
                let d_native = (v - y_native).abs();
                let core_native = smoothstep(0.029, 0.014, d_native) * wave_env;
                let halo_native = smoothstep(0.085, 0.014, d_native) * wave_env * 0.34;
                let a_native = (core_native + halo_native).clamp(0.0, 1.0);
                r = lerp(r, 56.0, a_native);
                g = lerp(g, 189.0, a_native);
                b = lerp(b, 248.0, a_native);

                // Shadowing echo contour (emerald #34D399), softly delayed right behind native.
                let y_echo = 0.54 - 0.135 * (TAU * (x_norm - 0.09) * 1.15 - 0.35).sin() * wave_env
                    + 0.025 * (TAU * (x_norm - 0.09) * 2.3).cos() * wave_env;
                let d_echo = (v - y_echo).abs();
                let core_echo = smoothstep(0.025, 0.011, d_echo) * wave_env;
                let halo_echo = smoothstep(0.072, 0.011, d_echo) * wave_env * 0.28;
                let a_echo = (core_echo + halo_echo).clamp(0.0, 1.0);
                r = lerp(r, 52.0, a_echo);
                g = lerp(g, 211.0, a_echo);
                b = lerp(b, 153.0, a_echo);
            }

            let idx = (py * s + px) * 4;
            rgba[idx] = r.clamp(0.0, 255.0).round() as u8;
            rgba[idx + 1] = g.clamp(0.0, 255.0).round() as u8;
            rgba[idx + 2] = b.clamp(0.0, 255.0).round() as u8;
            rgba[idx + 3] = (mask * 255.0).clamp(0.0, 255.0).round() as u8;
        }
    }

    rgba
}

/// Build an Iced window icon (64×64 RGBA).
#[allow(dead_code)] // Shared via `#[path]` in examples/export_icon.rs.
pub fn window_icon() -> Option<iced::window::Icon> {
    iced::window::icon::from_rgba(render_app_icon_rgba(64), 64, 64).ok()
}

/// Encode an 8-bit RGBA buffer into a valid PNG byte stream using stored DEFLATE blocks.
#[allow(dead_code)]
pub fn encode_rgba_png(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let row_bytes = (width as usize).checked_mul(4).unwrap_or(0);
    let expected_len = row_bytes.checked_mul(height as usize).unwrap_or(0);
    if width == 0 || height == 0 || expected_len == 0 || rgba.len() < expected_len {
        return Vec::new();
    }

    let mut png = Vec::new();
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    // IHDR chunk.
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // color type RGBA
    ihdr.push(0); // compression deflate
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut png, b"IHDR", &ihdr);

    // Filtered scanlines (filter type 0 = None).
    let mut raw = Vec::with_capacity((row_bytes + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0);
        let start = y * row_bytes;
        raw.extend_from_slice(&rgba[start..start + row_bytes]);
    }

    // Wrap raw bytes in a valid zlib stream using uncompressed DEFLATE blocks (<= 65535 bytes each).
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let chunks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let is_last = i + 1 == chunks.len();
        zlib.push(u8::from(is_last));
        let len = chunk.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    let adler = adler32(&raw);
    zlib.extend_from_slice(&adler.to_be_bytes());

    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let mut crc_buf = Vec::with_capacity(4 + data.len());
    crc_buf.extend_from_slice(chunk_type);
    crc_buf.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut s1 = 1_u32;
    let mut s2 = 0_u32;
    for &b in bytes {
        s1 = (s1 + u32::from(b)) % MOD_ADLER;
        s2 = (s2 + s1) % MOD_ADLER;
    }
    (s2 << 16) | s1
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn icon_renders_expected_dimensions_and_transparent_corners() {
        let rgba = render_app_icon_rgba(64);
        assert_eq!(rgba.len(), 64 * 64 * 4);
        // Corner pixel outside squircle must be transparent.
        assert_eq!(rgba[3], 0);
        // Center pixel must be opaque.
        let center_a = rgba[((32 * 64) + 32) * 4 + 3];
        assert_eq!(center_a, 255);
    }

    #[test]
    fn png_encoder_writes_valid_header_and_iend() {
        let rgba = render_app_icon_rgba(16);
        let png = encode_rgba_png(&rgba, 16, 16);
        assert_eq!(&png[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert!(png.ends_with(b"IEND\xaeB`\x82"));
    }
}
