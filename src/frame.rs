use anyhow::{ensure, Result};
use std::{fs::File, io::BufWriter, path::Path};

/// Frames use the original worker format: top-left origin and BGR bytes.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgr: Vec<u8>,
}

impl Frame {
    pub fn from_renderer(width: u32, height: u32, rgba: &[u8]) -> Result<Self> {
        Self::renderer_region(width, height, rgba, (0, height as i32, 0, width as i32))
    }

    pub fn renderer_region(
        width: u32, height: u32, rgba: &[u8],
        (top, bottom, left, right): crate::vision::Region,
    ) -> Result<Self> {
        ensure!(
            0 <= top && top < bottom && bottom as u32 <= height
                && 0 <= left && left < right && right as u32 <= width,
            "invalid capture region"
        );
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| anyhow::anyhow!("frame dimensions overflow"))?;
        ensure!(rgba.len() >= expected, "invalid RGBA frame");
        let src_stride = width as usize * 4;
        let first = (height as usize - bottom as usize) * src_stride;
        let end = (height as usize - top as usize) * src_stride;
        let width = (right - left) as u32;
        let height = (bottom - top) as u32;
        let dst_stride = width as usize * 3;
        let mut bgr = vec![0; height as usize * dst_stride];
        for (row, target_row) in rgba[first..end]
            .chunks_exact(src_stride)
            .rev()
            .zip(bgr.chunks_exact_mut(dst_stride))
        {
            let source_row = &row[left as usize * 4..right as usize * 4];
            for (pixel, target) in source_row
                .chunks_exact(4)
                .zip(target_row.chunks_exact_mut(3))
            {
                target[0] = pixel[2];
                target[1] = pixel[1];
                target[2] = pixel[0];
            }
        }
        Ok(Self { width, height, bgr })
    }

    pub fn save_png(&self, path: &Path) -> Result<()> {
        let mut encoder =
            png::Encoder::new(BufWriter::new(File::create(path)?), self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        let mut rgb = self.bgr.clone();
        for pixel in rgb.chunks_exact_mut(3) {
            pixel.swap(0, 2);
        }
        writer.write_image_data(&rgb)?;
        Ok(())
    }

    pub fn shape(&self) -> [u32; 3] {
        [self.height, self.width, 3]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vertically_flips_and_converts_rgba_to_bgr() {
        let frame = Frame::from_renderer(
            2,
            2,
            &[1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255],
        )
        .unwrap();
        assert_eq!(frame.shape(), [2, 2, 3]);
        assert_eq!(frame.bgr, [9, 8, 7, 12, 11, 10, 3, 2, 1, 6, 5, 4]);
    }
}
