//! Choosing between the system's text recognition and the PaddleOCR models (see
//! [`crate::text_models`]).

use std::sync::atomic::Ordering;

use lectoscan_doc::paddle;

use super::Core;
use crate::i18n::{t, tf};
use crate::settings::{OcrEngine, Settings};
use crate::text_models::{Info, TextModels, client, files};

impl Core {
    /// Lets the user choose the PaddleOCR models: the desktop app. The service has its own
    /// options for them and leaves this setting alone.
    pub fn with_text_models(mut self) -> Core {
        self.text_models = Some(TextModels::new(&self.dirs.base));
        self.apply_text_models(&self.settings());
        self
    }

    /// Reads with what `s` chooses from now on. Models that are missing or unusable are only
    /// logged: the system's text recognition reads then.
    pub(super) fn apply_text_models(&self, s: &Settings) {
        let Some(models) = &self.text_models else {
            return;
        };
        match (s.ocr_engine, paddle::in_use()) {
            (OcrEngine::Paddle, false) if models.ready() => {
                match paddle::use_models(models.dir()) {
                    Ok(()) => self.log.info("text recognition: PaddleOCR"),
                    Err(e) => self.log.warn(format!(
                        "text recognition: the system's, because PaddleOCR cannot be used: {e}"
                    )),
                }
            }
            (OcrEngine::Paddle, false) => self.log.warn(
                "text recognition: the system's, because the PaddleOCR models are not here (the \
                 settings load them)",
            ),
            (OcrEngine::System, true) => {
                paddle::stop();
                self.log.info("text recognition: the system's");
            }
            _ => {}
        }
    }

    /// Whether the models are here and in use.
    pub fn text_models_info(&self) -> Info {
        Info {
            ready: self.text_models.as_ref().is_some_and(TextModels::ready),
            active: self.text_models.is_some() && paddle::in_use(),
        }
    }

    /// Fetches the models and reads with them from then on; `progress` hears the bytes done and
    /// the bytes in all.
    pub async fn fetch_text_models(&self, progress: impl FnMut(u64, u64)) -> Result<Info, String> {
        let Some(models) = &self.text_models else {
            return Err(t("error.text_models_unusable"));
        };
        if self.fetching_models.swap(true, Ordering::SeqCst) {
            return Err(t("error.text_models_busy"));
        }
        let got = match client() {
            Ok(c) => models.fetch(&c, &files(), progress).await,
            Err(e) => Err(e),
        };
        self.fetching_models.store(false, Ordering::SeqCst);
        if let Err(e) = got {
            self.log
                .warn(format!("text recognition: PaddleOCR not loaded: {e}"));
            return Err(tf("error.text_models", &[("error", &e.to_string())]));
        }
        self.log.info("text recognition: PaddleOCR models loaded");
        let mut s = self.settings();
        s.ocr_engine = OcrEngine::Paddle;
        self.set_settings(s)?;
        let info = self.text_models_info();
        if info.active {
            Ok(info)
        } else {
            Err(t("error.text_models_unusable"))
        }
    }

    /// Reads with the system's text recognition again and deletes the models.
    pub fn remove_text_models(&self) -> Result<Info, String> {
        let mut s = self.settings();
        if s.ocr_engine != OcrEngine::System {
            s.ocr_engine = OcrEngine::System;
            self.set_settings(s)?;
        }
        if let Some(models) = &self.text_models {
            models
                .remove()
                .map_err(|e| tf("error.text_models_kept", &[("error", &e.to_string())]))?;
            self.log.info("text recognition: PaddleOCR models deleted");
        }
        Ok(self.text_models_info())
    }
}
