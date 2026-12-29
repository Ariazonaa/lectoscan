//! Tells when a step on a page suddenly gets much slower. Each step's time is measured against a
//! fixed piece of work on the same machine, so that a slow or busy one does not count as a slow
//! step; the limits are about four times what the steps took when they were set. Run with
//! `--nocapture` for the measurements. A step that has a good reason to take longer gets a new
//! limit here.

use std::hint::black_box;
use std::time::{Duration, Instant};

use image::{Rgb, RgbImage, imageops};
use lectoscan_doc::page::{Options, decode, prepare, to_gray};
use lectoscan_doc::{blank, clean, crop, deskew, holes, kind, mrc, patch, qr, streaks, tone};

/// The text drawing of the test page generator (bundled Go fonts), shared rather than copied.
#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;
#[allow(dead_code)]
#[path = "common/letter.rs"]
mod letter;

const DPI: u16 = letter::DPI;

fn time<T>(work: impl FnOnce() -> T) -> Duration {
    let start = Instant::now();
    black_box(work());
    start.elapsed()
}

/// The fixed piece of work: every pixel of an A4 page and its neighbours, a few times over.
fn yardstick(page: &RgbImage) -> u64 {
    let (w, h) = (page.width() as usize, page.height() as usize);
    let mut from: Vec<u8> = page.as_raw().clone();
    let mut to = from.clone();
    for _ in 0..4 {
        for y in 1..h - 1 {
            for i in y * w * 3 + 3..(y + 1) * w * 3 - 3 {
                let around = [i - 3, i + 3, i - w * 3, i + w * 3];
                let sum: u32 = around.iter().map(|n| u32::from(from[*n])).sum();
                to[i] = ((sum + 4 * u32::from(from[i])) / 8) as u8;
            }
        }
        std::mem::swap(&mut from, &mut to);
    }
    from.iter().map(|v| u64::from(*v)).sum()
}

#[test]
fn no_step_gets_much_slower() {
    let jpeg = letter::letters().remove(0).jpeg;
    let page = decode(&jpeg).unwrap();
    // the same page a little askew on the wider feeder
    let mut feeder = RgbImage::from_pixel(page.width() + 130, page.height() + 60, Rgb([205; 3]));
    let small = imageops::crop_imm(&page, 60, 60, page.width() - 120, page.height() - 120);
    let askew = deskew::rotate(&small.to_image(), 1.0, Rgb([205; 3]));
    imageops::overlay(&mut feeder, &askew, 60, 20);
    let mut scan = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut scan, 75)
        .encode_image(&feeder)
        .unwrap();
    let gray = to_gray(&page);
    let bits = tone::binarize(&gray, DPI);
    let g4 = tone::ccitt_g4(&bits);
    let small = mrc::Compression {
        quality: mrc::Quality::Normal,
        mrc: true,
    };
    let whole = Options {
        dpi: DPI,
        crop: true,
        straighten_text: true,
        clean: true,
        holes: true,
        sharpen: true,
        mode: tone::Mode::Auto,
        enhance_photo: false,
        photo_cut: false,
        find_pale: false,
        quality: mrc::Quality::Normal,
    };

    /// A step's name, its limit in yardsticks, and the step.
    type Step<'a> = (&'static str, f64, Box<dyn Fn() + 'a>);
    macro_rules! step {
        ($name:literal, $limit:literal, $work:expr) => {
            (
                $name,
                $limit,
                Box::new(|| {
                    black_box($work);
                }) as Box<dyn Fn()>,
            )
        };
    }
    let steps: Vec<Step> = vec![
        step!("decode", 0.4, decode(&jpeg).unwrap()),
        step!("cut", 2.5, crop::paper_cut(&feeder)),
        step!("cut and turn", 5.0, crop::crop_image(&feeder).unwrap()),
        step!("lines askew", 0.5, deskew::find_skew(&page, DPI)),
        step!("clean", 1.6, clean::clean(&mut page.clone(), DPI)),
        step!("holes", 0.7, holes::find(&page, DPI)),
        step!("streaks", 0.2, streaks::dark_streaks(&page, DPI)),
        step!("blank", 1.2, blank::is_blank(&page, DPI)),
        step!("colour or grey", 0.3, tone::judge(&page, DPI)),
        step!("sharpen", 3.0, tone::sharpen_text(&mut page.clone(), DPI)),
        step!("photo or print", 0.15, kind::picture_share(&page, DPI)),
        step!("black and white", 0.7, tone::binarize(&gray, DPI)),
        step!("fax", 0.2, tone::ccitt_g4(&bits)),
        step!(
            "fax back",
            0.15,
            tone::decode_g4(&g4, page.width(), page.height()).unwrap()
        ),
        step!("QR codes", 0.4, qr::codes_in(&gray, DPI)),
        step!("patch codes", 0.4, patch::is_separator(&gray, DPI)),
        step!(
            "small PDF",
            3.0,
            mrc::encode(&jpeg, false, DPI, small).unwrap()
        ),
        step!("everything", 16.0, prepare(&scan, whole).unwrap()),
    ];

    let mut slow = Vec::new();
    for (name, limit, work) in steps {
        // the best of a few: whatever else the machine does only ever adds time
        let mut best = (Duration::MAX, Duration::MAX);
        let mut share = f64::MAX;
        for round in 0..6 {
            best.0 = best.0.min(time(|| yardstick(&page)));
            best.1 = best.1.min(time(&work));
            share = best.1.as_secs_f64() / best.0.as_secs_f64();
            if round >= 1 && share < limit {
                break;
            }
        }
        println!("{name:16} {share:6.2} of {limit:5.2}  ({:?})", best.1);
        if share >= limit {
            slow.push(format!("{name}: {share:.2} yardsticks, at most {limit}"));
        }
    }
    assert!(slow.is_empty(), "slower than before:\n{}", slow.join("\n"));
}
