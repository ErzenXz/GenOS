
#[cfg(test)]
mod f72_historical_phase {
    use super::*;
    #[test]
    fn clipped_line_retains_original_phase_and_padding() {
        const CANARY: u32 = 0xa5c35a3c;
        let mut pixels = [CANARY; 24];
        let red = Color::rgb(255, 0, 0);
        {
            let mut fb = FramebufferDevice::from_pixels(4, 4, 5, PixelFormat::Rgb, &mut pixels, None).unwrap();
            fb.line(Point::new(-2, -2), Point::new(0, 2), 1, red, Rect::new(0, 0, 4, 4));
        }
        for y in 0..4 { assert_eq!(pixels[y * 5 + 4], CANARY, "row padding {y}"); }
        assert!(pixels[20..].iter().all(|p| *p == CANARY), "tail canaries");
        assert_eq!(pixels[5], u32::from_ne_bytes([255, 0, 0, 0]), "original Bresenham phase must retain pixel (0,1)");
    }
}
