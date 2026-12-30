//! What a scanner says about itself: `ScannerCapabilities` and `ScannerStatus`. Elements are found
//! by their local name: makers differ in prefixes, order and the namespace's version.

use roxmltree::{Document, Node};

/// The resolutions an input takes, in dpi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolutions {
    List(Vec<u16>),
    Range { min: u16, max: u16, step: u16 },
}

/// What Lectoscan offers of a range.
const USUAL: [u16; 6] = [150, 200, 300, 400, 600, 1200];

impl Resolutions {
    /// Those to choose from.
    pub fn list(&self) -> Vec<u16> {
        match self {
            Resolutions::List(l) => l.clone(),
            Resolutions::Range { .. } => {
                let mut l: Vec<u16> = USUAL.iter().map(|d| self.nearest(*d)).collect();
                l.dedup();
                l
            }
        }
    }

    /// The one closest to `dpi`, the finer of two as close.
    pub fn nearest(&self, dpi: u16) -> u16 {
        match self {
            Resolutions::List(l) => l
                .iter()
                .copied()
                .min_by_key(|d| (d.abs_diff(dpi), u16::MAX - d))
                .unwrap_or(dpi),
            Resolutions::Range { min, max, step } => {
                let d = dpi.clamp(*min, *max);
                min + (d - min) / (*step).max(1) * (*step).max(1)
            }
        }
    }
}

/// The glass, or the feeder for one or both sides. Lengths in 1/300 inch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub max_width: u32,
    pub max_height: u32,
    pub resolutions: Resolutions,
    pub color: bool,
    pub gray: bool,
    /// It delivers JPEG.
    pub jpeg: bool,
}

/// What a scanner can do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    pub name: String,
    pub version: String,
    /// The same however its address changes, in small letters; empty when it tells none.
    pub uuid: String,
    pub glass: Option<Input>,
    pub feeder: Option<Input>,
    pub both_sides: Option<Input>,
}

/// The feeder as the status tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feeder {
    Loaded,
    Empty,
    Jam,
    DoubleFeed,
    Open,
    /// Not told, or a word not known here.
    Unknown,
}

/// The scanner's status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Busy with a job, or testing itself.
    pub busy: bool,
    pub stopped: bool,
    pub feeder: Feeder,
    /// Path of each job and whether it still runs.
    pub jobs: Vec<(String, bool)>,
}

fn named<'a>(n: Node<'a, 'a>, name: &'static str) -> impl Iterator<Item = Node<'a, 'a>> {
    n.descendants().filter(move |d| d.tag_name().name() == name)
}

fn text<'a>(n: Node<'a, 'a>, name: &'static str) -> Option<&'a str> {
    named(n, name).next()?.text().map(str::trim)
}

fn number(n: Node<'_, '_>, name: &'static str) -> Option<u32> {
    text(n, name)?.parse().ok()
}

fn parse(xml: &str) -> Result<Document<'_>, String> {
    Document::parse(xml.trim_start_matches('\u{feff}').trim_start()).map_err(|e| e.to_string())
}

fn resolutions(n: Node<'_, '_>) -> Option<Resolutions> {
    let dpi = |n, name| number(n, name).and_then(|v| u16::try_from(v).ok());
    let mut list: Vec<u16> = named(n, "DiscreteResolution")
        // a page with other resolutions across and down would be distorted
        .filter_map(|r| {
            let x = dpi(r, "XResolution")?;
            (dpi(r, "YResolution") == Some(x) && x >= 50).then_some(x)
        })
        .collect();
    list.sort_unstable();
    list.dedup();
    if !list.is_empty() {
        return Some(Resolutions::List(list));
    }
    let range = named(n, "XResolutionRange").next()?;
    let (min, max) = (dpi(range, "Min")?.max(50), dpi(range, "Max")?);
    (min <= max).then_some(Resolutions::Range {
        min,
        max,
        step: dpi(range, "Step").unwrap_or(1).max(1),
    })
}

fn input(caps: Node<'_, '_>, root: Node<'_, '_>) -> Option<Input> {
    // a profile may be described once and only be named afterwards
    let own = named(caps, "SettingProfile").next();
    let profile = match own.and_then(|p| p.attribute("ref").or_else(|| p.attribute("name"))) {
        Some(name) if own.is_some_and(|p| resolutions(p).is_none()) => {
            named(root, "SettingProfile")
                .find(|p| p.attribute("name") == Some(name) && resolutions(*p).is_some())
        }
        _ => own,
    }
    .unwrap_or(caps);
    let modes: Vec<&str> = named(profile, "ColorMode")
        .filter_map(|m| m.text())
        .map(str::trim)
        .collect();
    Some(Input {
        max_width: number(caps, "MaxWidth")?,
        max_height: number(caps, "MaxHeight")?,
        resolutions: resolutions(profile)?,
        color: modes.contains(&"RGB24"),
        gray: modes.contains(&"Grayscale8"),
        jpeg: ["DocumentFormat", "DocumentFormatExt"]
            .into_iter()
            .flat_map(|n| named(profile, n))
            .any(|f| f.text().is_some_and(|t| t.trim() == "image/jpeg")),
    })
}

/// Reads `ScannerCapabilities`.
pub fn capabilities(xml: &str) -> Result<Capabilities, String> {
    let doc = parse(xml)?;
    let root = doc.root_element();
    if root.tag_name().name() != "ScannerCapabilities" {
        return Err(format!("not a scanner: {}", root.tag_name().name()));
    }
    let of = |name| named(root, name).next().and_then(|n| input(n, root));
    let c = Capabilities {
        name: text(root, "MakeAndModel").unwrap_or_default().to_owned(),
        version: text(root, "Version").unwrap_or("2.0").to_owned(),
        uuid: text(root, "UUID")
            .map(|u| u.trim_start_matches("urn:uuid:").to_ascii_lowercase())
            .unwrap_or_default(),
        glass: of("PlatenInputCaps"),
        feeder: of("AdfSimplexInputCaps"),
        both_sides: of("AdfDuplexInputCaps"),
    };
    if c.glass.is_none() && c.feeder.is_none() && c.both_sides.is_none() {
        return Err("no glass and no feeder Lectoscan can use".to_owned());
    }
    Ok(c)
}

/// Reads `ScannerStatus`.
pub fn status(xml: &str) -> Result<Status, String> {
    let doc = parse(xml)?;
    let root = doc.root_element();
    if root.tag_name().name() != "ScannerStatus" {
        return Err(format!("not a status: {}", root.tag_name().name()));
    }
    let state = root
        .children()
        .find(|n| n.tag_name().name() == "State")
        .and_then(|n| n.text())
        .map_or("", str::trim);
    Ok(Status {
        busy: matches!(state, "Processing" | "Testing"),
        stopped: matches!(state, "Stopped" | "Down"),
        feeder: match text(root, "AdfState") {
            Some("ScannerAdfLoaded" | "ScannerAdfProcessing") => Feeder::Loaded,
            Some("ScannerAdfEmpty") => Feeder::Empty,
            Some("ScannerAdfJam" | "ScannerAdfMispick") => Feeder::Jam,
            Some("ScannerAdfMultipickDetected") => Feeder::DoubleFeed,
            Some("ScannerAdfHatchOpen") => Feeder::Open,
            _ => Feeder::Unknown,
        },
        jobs: named(root, "JobInfo")
            .filter_map(|j| {
                let runs = matches!(text(j, "JobState")?, "Processing" | "Pending");
                Some((text(j, "JobUri")?.to_owned(), runs))
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up printer with a glass and a feeder for one side, written as some makers do: other
    /// prefixes, a range of resolutions, the feeder's profile only named.
    const PRINTER: &str = r#"<?xml version="1.0"?>
<e:ScannerCapabilities xmlns:e="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:p="http://www.pwg.org/schemas/2010/12/sm">
  <p:Version>2.6</p:Version>
  <p:MakeAndModel>Made-up Jet 100</p:MakeAndModel>
  <e:UUID>urn:uuid:AB-1</e:UUID>
  <e:SettingProfiles><e:SettingProfile name="p1">
    <e:ColorModes><e:ColorMode>Grayscale8</e:ColorMode><e:ColorMode>RGB24</e:ColorMode></e:ColorModes>
    <e:DocumentFormats><p:DocumentFormat>image/jpeg</p:DocumentFormat></e:DocumentFormats>
    <e:SupportedResolutions><e:ResolutionRange>
      <e:XResolutionRange><e:Min>75</e:Min><e:Max>1200</e:Max><e:Normal>300</e:Normal><e:Step>25</e:Step></e:XResolutionRange>
      <e:YResolutionRange><e:Min>75</e:Min><e:Max>1200</e:Max><e:Normal>300</e:Normal><e:Step>25</e:Step></e:YResolutionRange>
    </e:ResolutionRange></e:SupportedResolutions>
  </e:SettingProfile></e:SettingProfiles>
  <e:Platen><e:PlatenInputCaps>
    <e:MaxWidth>2550</e:MaxWidth><e:MaxHeight>3508</e:MaxHeight>
    <e:SettingProfiles><e:SettingProfile ref="p1"/></e:SettingProfiles>
  </e:PlatenInputCaps></e:Platen>
  <e:Adf><e:AdfSimplexInputCaps>
    <e:MaxWidth>2550</e:MaxWidth><e:MaxHeight>4200</e:MaxHeight>
    <e:SettingProfiles><e:SettingProfile>
      <e:ColorModes><e:ColorMode>Grayscale8</e:ColorMode></e:ColorModes>
      <e:DocumentFormats><p:DocumentFormat>application/pdf</p:DocumentFormat><e:DocumentFormatExt>image/jpeg</e:DocumentFormatExt></e:DocumentFormats>
      <e:SupportedResolutions><e:DiscreteResolutions>
        <e:DiscreteResolution><e:XResolution>300</e:XResolution><e:YResolution>300</e:YResolution></e:DiscreteResolution>
        <e:DiscreteResolution><e:XResolution>600</e:XResolution><e:YResolution>300</e:YResolution></e:DiscreteResolution>
        <e:DiscreteResolution><e:XResolution>100</e:XResolution><e:YResolution>100</e:YResolution></e:DiscreteResolution>
      </e:DiscreteResolutions></e:SupportedResolutions>
    </e:SettingProfile></e:SettingProfiles>
  </e:AdfSimplexInputCaps></e:Adf>
</e:ScannerCapabilities>"#;

    #[test]
    fn a_printer_with_a_glass_and_a_feeder() {
        let c = capabilities(PRINTER).unwrap();
        assert_eq!(
            (c.name.as_str(), c.version.as_str()),
            ("Made-up Jet 100", "2.6")
        );
        assert_eq!(c.both_sides, None);
        assert_eq!(c.uuid, "ab-1", "as the search has it");
        let glass = c.glass.unwrap();
        assert!(glass.color && glass.gray && glass.jpeg);
        assert_eq!((glass.max_width, glass.max_height), (2550, 3508));
        assert_eq!(glass.resolutions.list(), [150, 200, 300, 400, 600, 1200]);
        assert_eq!(glass.resolutions.nearest(310), 300);
        assert_eq!(glass.resolutions.nearest(9999), 1200);
        let feeder = c.feeder.unwrap();
        assert!(!feeder.color && feeder.gray && feeder.jpeg);
        assert_eq!(feeder.resolutions, Resolutions::List(vec![100, 300]));
        assert_eq!(feeder.resolutions.nearest(200), 300, "the finer of two");
    }

    #[test]
    fn what_is_no_scanner_is_refused() {
        for bad in [
            "",
            "<html><body>Error</body></html>",
            "<ScannerCapabilities/>",
            "{}",
        ] {
            assert!(capabilities(bad).is_err(), "{bad}");
            assert!(status(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_status_names_state_feeder_and_jobs() {
        let xml = |state: &str, adf: &str| {
            format!(
                "<s:ScannerStatus xmlns:s='s' xmlns:p='p'><p:State>{state}</p:State>{adf}\
                 <s:Jobs><s:JobInfo><p:JobUri>/eSCL/ScanJobs/1</p:JobUri><p:JobState>Processing\
                 </p:JobState></s:JobInfo><s:JobInfo><p:JobUri>/eSCL/ScanJobs/0</p:JobUri>\
                 <p:JobState>Completed</p:JobState></s:JobInfo></s:Jobs></s:ScannerStatus>"
            )
        };
        let s = status(&xml("Idle", "<s:AdfState>ScannerAdfLoaded</s:AdfState>")).unwrap();
        assert!(!s.busy && !s.stopped);
        assert_eq!(s.feeder, Feeder::Loaded);
        let jobs = [
            ("/eSCL/ScanJobs/1".to_owned(), true),
            ("/eSCL/ScanJobs/0".to_owned(), false),
        ];
        assert_eq!(s.jobs, jobs);
        let s = status(&xml("Processing", "")).unwrap();
        assert!(s.busy);
        assert_eq!(s.feeder, Feeder::Unknown);
        let s = status(&xml(
            "Down",
            "<s:AdfState>ScannerAdfMultipickDetected</s:AdfState>",
        ));
        assert_eq!(s.unwrap().feeder, Feeder::DoubleFeed);
    }
}
