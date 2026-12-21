//! Starting at login on macOS: a LaunchAgent, the file `<label>.plist` in
//! `~/Library/LaunchAgents`, which macOS reads at every login. Its label is the app's identifier
//! (`app.lectoscan.desktop`) and it names the app bundle in `AssociatedBundleIdentifiers`, so
//! System Settings > General > Login Items shows it as Lectoscan with its icon.
//!
//! On macOS the entry is the truth about starting at login (as the registry on Windows): the
//! user may also remove it in System Settings. The setting follows it at every start.
//!
//! Before 0.2.0 the entry was `Lectoscan.plist` with the label `Lectoscan` and no bundle (written
//! by the autostart plugin): [`migrate`] replaces it.

use std::path::PathBuf;

use crate::after_save::escape_markup;
use crate::legacy::{AutostartEntry, move_autostart};

/// The label (and file name) of the entry before 0.2.0.
pub const OLD_LABEL: &str = "Lectoscan";

/// One LaunchAgent that starts `program` with `args` at login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchAgent {
    /// The folder of the LaunchAgents (`~/Library/LaunchAgents`).
    pub dir: PathBuf,
    /// The label, also the file's name: the app's identifier.
    pub label: String,
    /// The program file to start.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// The bundle identifier System Settings shows the entry under.
    pub bundle: String,
}

impl LaunchAgent {
    /// The app's entry: label and bundle `identifier`, in the user's LaunchAgents folder
    /// (`None` without a home folder).
    pub fn for_app(identifier: &str, program: PathBuf, args: &[&str]) -> Option<LaunchAgent> {
        Some(LaunchAgent {
            dir: user_dir()?,
            label: identifier.to_owned(),
            program,
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            bundle: identifier.to_owned(),
        })
    }

    /// `<dir>/<label>.plist`.
    pub fn file(&self) -> PathBuf {
        self.dir.join(format!("{}.plist", self.label))
    }

    /// The property list macOS reads.
    pub fn plist(&self) -> String {
        let strings = |items: &[String]| -> String {
            items
                .iter()
                .map(|s| format!("\n\t\t<string>{}</string>", escape_markup(s)))
                .collect()
        };
        let mut arguments = vec![self.program.display().to_string()];
        arguments.extend(self.args.iter().cloned());
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>Label</key>\n\
             \t<string>{}</string>\n\
             \t<key>AssociatedBundleIdentifiers</key>\n\
             \t<array>{}\n\t</array>\n\
             \t<key>ProgramArguments</key>\n\
             \t<array>{}\n\t</array>\n\
             \t<key>RunAtLoad</key>\n\
             \t<true/>\n\
             </dict>\n\
             </plist>\n",
            escape_markup(&self.label),
            strings(std::slice::from_ref(&self.bundle)),
            strings(&arguments),
        )
    }
}

impl AutostartEntry for LaunchAgent {
    fn present(&self) -> Result<bool, String> {
        Ok(self.file().is_file())
    }

    fn add(&self) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        std::fs::write(self.file(), self.plist()).map_err(|e| e.to_string())
    }

    fn remove(&self) -> Result<(), String> {
        match std::fs::remove_file(self.file()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

/// The entry before 0.2.0 (`Lectoscan.plist`) in `dir`.
struct OldAgent(PathBuf);

impl AutostartEntry for OldAgent {
    fn present(&self) -> Result<bool, String> {
        Ok(self.0.is_file())
    }

    fn add(&self) -> Result<(), String> {
        Err("the old entry is never written".to_owned())
    }

    fn remove(&self) -> Result<(), String> {
        std::fs::remove_file(&self.0).map_err(|e| e.to_string())
    }
}

/// Replaces the entry before 0.2.0 (`Lectoscan.plist` in the entry's folder) by `new`: an old
/// entry means the user turned starting at login on, whatever the settings file says. Returns
/// whether an old entry was replaced.
pub fn migrate(new: &LaunchAgent) -> Result<bool, String> {
    let old = new.dir.join(format!("{OLD_LABEL}.plist"));
    if old == new.file() {
        return Ok(false);
    }
    move_autostart(&OldAgent(old), new, true)
}

/// `~/Library/LaunchAgents`.
fn user_dir() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join("Library").join("LaunchAgents"))
}
