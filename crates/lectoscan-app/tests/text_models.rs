//! Choosing PaddleOCR in the desktop app. One test: what reads the text counts for the whole
//! program.

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::settings::OcrEngine;
use lectoscan_app::text_models::{DIR, Info};

#[test]
fn the_choice_is_kept_and_missing_models_leave_the_systems_text_recognition() {
    let dir = std::env::temp_dir().join(format!("lectoscan-engine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let new = || Core::new(AppDirs { base: dir.clone() });
    let log = || std::fs::read_to_string(dir.join("logs/lectoscan.log")).unwrap_or_default();
    let nothing = Info {
        ready: false,
        active: false,
    };
    let core = new().with_text_models();
    assert_eq!(core.settings().ocr_engine, OcrEngine::System);
    assert_eq!(core.text_models_info(), nothing);
    assert!(!log().contains("PaddleOCR"));

    // chosen without its models (a backup from another PC)
    let mut s = core.settings();
    s.ocr_engine = OcrEngine::Paddle;
    core.set_settings(s).unwrap();
    assert_eq!(core.text_models_info(), nothing);
    assert!(log().contains("the PaddleOCR models are not here"));
    let core = new().with_text_models();
    assert_eq!(core.settings().ocr_engine, OcrEngine::Paddle);

    // the service keeps its own choice, whatever the settings say
    assert_eq!(new().text_models_info(), nothing);

    // deleting: back to the system's, someone else's file stays
    std::fs::create_dir_all(dir.join(DIR)).unwrap();
    std::fs::write(dir.join(DIR).join("note.txt"), "x").unwrap();
    std::fs::write(dir.join(DIR).join("det.onnx"), "x").unwrap();
    assert_eq!(core.remove_text_models().unwrap(), nothing);
    assert_eq!(core.settings().ocr_engine, OcrEngine::System);
    assert!(!dir.join(DIR).join("det.onnx").exists());
    assert!(dir.join(DIR).join("note.txt").exists());

    // with the real models (LECTOSCAN_TEST_PADDLE: a folder with both): used, let go, used again
    if let Ok(from) = std::env::var("LECTOSCAN_TEST_PADDLE") {
        for f in ["det.onnx", "rec.onnx"] {
            std::fs::copy(std::path::Path::new(&from).join(f), dir.join(DIR).join(f)).unwrap();
        }
        let choose = |e| {
            let mut s = core.settings();
            s.ocr_engine = e;
            core.set_settings(s).unwrap();
            core.text_models_info()
        };
        let used = Info {
            ready: true,
            active: true,
        };
        assert_eq!(choose(OcrEngine::Paddle), used);
        assert!(!choose(OcrEngine::System).active);
        assert_eq!(choose(OcrEngine::Paddle), used);
        assert_eq!(core.remove_text_models().unwrap(), nothing);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
