//! Six plain numbered pages (three sheets, front and back) for the app tests: a coloured header
//! with "Testblatt N", a big page number, the side, grey bars as text and a triangle at the
//! bottom right that shows how the page was turned.

use crate::draw::{Anchor, Canvas, Face, Fonts};
use image::RgbImage;

pub const WIDTH: u32 = 1240;
pub const HEIGHT: u32 = 1754;

pub fn pages(fonts: &Fonts) -> Vec<(String, RgbImage)> {
    let (w, h) = (WIDTH as f32, HEIGHT as f32);
    let big = Face::new(&fonts.bold, 260.0);
    let small = Face::new(&fonts.regular, 54.0);
    let colors = [
        [47, 107, 255],
        [220, 38, 38],
        [22, 163, 74],
        [234, 179, 8],
        [147, 51, 234],
        [14, 165, 233],
    ];
    let mut out = Vec::new();
    for (i, color) in colors.into_iter().enumerate() {
        let mut c = Canvas::new(WIDTH, HEIGHT, [250, 250, 250]);
        c.rect(0.0, 0.0, w, 160.0, color);
        let sheet = i / 2 + 1;
        let side = if i % 2 == 0 {
            "Vorderseite"
        } else {
            "Rückseite"
        };
        c.text(
            80.0,
            40.0,
            &format!("Testblatt {sheet}"),
            small,
            [255, 255, 255],
            Anchor::LeftTop,
        );
        c.text(
            w / 2.0,
            h / 2.0 - 60.0,
            &(i + 1).to_string(),
            big,
            [24, 24, 27],
            Anchor::Center,
        );
        c.text(
            w / 2.0,
            h / 2.0 + 180.0,
            side,
            small,
            [82, 82, 91],
            Anchor::Center,
        );
        for k in 0..10 {
            let y = 1250.0 + k as f32 * 40.0;
            let len = ((w - 240.0) * (0.5 + 0.5 * ((k * 37) % 10) as f32 / 10.0)).floor();
            c.rect(120.0, y, 120.0 + len, y + 14.0, [212, 212, 216]);
        }
        // the triangle at the bottom right shows the rotation
        c.polygon(
            &[
                (w - 200.0, h - 200.0),
                (w - 80.0, h - 200.0),
                (w - 140.0, h - 80.0),
            ],
            color,
        );
        out.push((format!("p{}.jpg", i + 1), c.img));
    }
    out
}
