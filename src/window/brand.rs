//! Original simple graphite/C mark, rasterized from normalized shapes for native HICON.
const PATH: &[(f64, f64)] = &[
    (11.5, 4.4),
    (6., 4.4),
    (4.2, 6.2),
    (4.2, 9.8),
    (6., 11.6),
    (11.5, 11.6),
];
fn sample(x: f64, y: f64) -> [u8; 4] {
    // Rounded square: a neutral frame, angular original C mark, and one blue node.
    let qx = (x - 8.).abs() - 4.;
    let qy = (y - 8.).abs() - 4.;
    let corner = qx.max(0.).hypot(qy.max(0.));
    if corner > 3.1 {
        return [0, 0, 0, 0];
    }
    let distance = |a: (f64, f64), b: (f64, f64)| {
        let vx = b.0 - a.0;
        let vy = b.1 - a.1;
        let t = (((x - a.0) * vx + (y - a.1) * vy) / (vx * vx + vy * vy)).clamp(0., 1.);
        (x - a.0 - t * vx).hypot(y - a.1 - t * vy)
    };
    if (x - 11.7).hypot(y - 8.) <= 1.28 {
        return [145, 186, 255, 255];
    }
    if PATH.windows(2).any(|p| distance(p[0], p[1]) <= 0.82) {
        return [232, 236, 241, 255];
    }
    [36, 43, 52, 255]
}
fn pixel(x: u32, y: u32, size: u32) -> [u8; 4] {
    let mut sum = [0u32; 3];
    let mut covered = 0u32;
    for dy in 0..4 {
        for dx in 0..4 {
            let sx = (f64::from(x) + (f64::from(dx) + 0.5) / 4.) * 16. / f64::from(size);
            let sy = (f64::from(y) + (f64::from(dy) + 0.5) / 4.) * 16. / f64::from(size);
            let c = sample(sx, sy);
            if c[3] != 0 {
                covered += 1;
                for i in 0..3 {
                    sum[i] += u32::from(c[i]);
                }
            }
        }
    }
    let averaged = |v: u32| v.checked_div(covered).unwrap_or(0) as u8;
    [
        averaged(sum[2]),
        averaged(sum[1]),
        averaged(sum[0]),
        ((covered * 255 + 8) / 16) as u8,
    ]
}
/// RT_ICON DIB payload, 32-bit BGRA bottom-up with aligned AND mask.
pub(super) fn icon_resource(size: u32) -> Vec<u8> {
    let size = size.clamp(16, 96);
    let mask_stride = size.div_ceil(32) * 4;
    let image_bytes = size * size * 4;
    let mut data = Vec::with_capacity((40 + image_bytes + mask_stride * size) as usize);
    for n in [40, size, size * 2] {
        data.extend(n.to_le_bytes());
    }
    data.extend(1u16.to_le_bytes());
    data.extend(32u16.to_le_bytes());
    data.extend(0u32.to_le_bytes());
    data.extend(image_bytes.to_le_bytes());
    for _ in 0..4 {
        data.extend(0u32.to_le_bytes());
    }
    let mut mask = vec![0u8; (mask_stride * size) as usize];
    for y in (0..size).rev() {
        let row = size - 1 - y;
        for x in 0..size {
            let p = pixel(x, y, size);
            data.extend(p);
            if p[3] == 0 {
                mask[(row * mask_stride + x / 8) as usize] |= 1 << (7 - x % 8);
            }
        }
    }
    data.extend(mask);
    data
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dib_sizes_and_alpha_mask_are_valid() {
        for size in [16, 24, 32, 48, 64, 96] {
            let data = icon_resource(size);
            let stride = size.div_ceil(32) * 4;
            assert_eq!(data.len(), (40 + size * size * 4 + stride * size) as usize);
            assert_eq!(u32::from_le_bytes(data[0..4].try_into().unwrap()), 40);
            assert_eq!(u32::from_le_bytes(data[4..8].try_into().unwrap()), size);
            assert_eq!(
                u32::from_le_bytes(data[8..12].try_into().unwrap()),
                size * 2
            );
            let pixels = &data[40..(40 + size * size * 4) as usize];
            assert_eq!(pixels[3], 0);
            assert!(pixels.as_chunks::<4>().0.contains(&[255, 186, 145, 255]));
            assert!(pixels.as_chunks::<4>().0.contains(&[241, 236, 232, 255]));
            let mask = &data[(40 + size * size * 4) as usize..];
            for y in 0..size {
                for x in 0..size {
                    let a = pixels[((y * size + x) * 4 + 3) as usize];
                    let bit = mask[(y * stride + x / 8) as usize] & (1 << (7 - x % 8));
                    assert_eq!(bit != 0, a == 0);
                }
            }
        }
    }
    #[test]
    fn bundled_ico_has_exact_generated_dibs() {
        let ico = include_bytes!("brand.ico");
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 4, 0]);
        for (i, size) in [16u32, 32, 48, 64].into_iter().enumerate() {
            let pos = 6 + i * 16;
            assert_eq!(ico[pos], size as u8);
            assert_eq!(ico[pos + 1], size as u8);
            let len = u32::from_le_bytes(ico[pos + 8..pos + 12].try_into().unwrap()) as usize;
            let offset = u32::from_le_bytes(ico[pos + 12..pos + 16].try_into().unwrap()) as usize;
            assert_eq!(&ico[offset..offset + len], icon_resource(size));
        }
    }
}
