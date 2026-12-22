//! The eSCL documents: what the scanner can do (`ScannerCapabilities`), how it is
//! (`ScannerStatus`), and reading a client's `ScanSettings`.
//!
//! The shapes follow the Mopria eSCL specification (version 2.63) as real scanners answer it; the
//! element order is the schema's, since some clients read it in order.

use lectoscan_app::profiles::ColorMode;

/// The eSCL namespace.
pub const SCAN_NS: &str = "http://schemas.hp.com/imaging/escl/2011/05/03";
/// The PWG semantic model namespace.
pub const PWG_NS: &str = "http://www.pwg.org/schemas/2010/12/sm";
/// The eSCL version answered.
pub const VERSION: &str = "2.63";
/// The resolutions offered (dpi), the same as the app's.
pub const RESOLUTIONS: [u16; 4] = [150, 200, 300, 600];
/// Resolution when a client names none.
pub const DEFAULT_DPI: u16 = 300;
/// Smallest paper: 50.8 mm square, in 1/300 inch.
pub const MIN_SIZE: u32 = 600;
/// Widest paper: 216 mm, in 1/300 inch.
pub const MAX_WIDTH: u32 = 2551;
/// Longest paper offered: 360 mm, in 1/300 inch.
pub const MAX_HEIGHT: u32 = 4252;
/// Sheets the feeder holds.
pub const FEEDER_CAPACITY: u32 = 50;

/// What the documents say about the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// Make and model, as clients show it.
    pub make_and_model: String,
    /// Stable per installation (see [`crate::Config::uuid`]).
    pub uuid: String,
    /// Address of the icon, if known.
    pub icon: Option<String>,
    /// The scanner reads both sides.
    pub duplex: bool,
}

/// Escapes text for XML content.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

/// One input's capabilities (the feeder single or double sided: both are the same).
fn input_caps(tag: &str) -> String {
    let mut x = String::new();
    x.push_str(&format!("    <scan:{tag}>\n"));
    x.push_str(&format!(
        "      <scan:MinWidth>{MIN_SIZE}</scan:MinWidth>\n"
    ));
    x.push_str(&format!(
        "      <scan:MaxWidth>{MAX_WIDTH}</scan:MaxWidth>\n"
    ));
    x.push_str(&format!(
        "      <scan:MinHeight>{MIN_SIZE}</scan:MinHeight>\n"
    ));
    x.push_str(&format!(
        "      <scan:MaxHeight>{MAX_HEIGHT}</scan:MaxHeight>\n"
    ));
    x.push_str("      <scan:MaxScanRegions>1</scan:MaxScanRegions>\n");
    x.push_str("      <scan:SettingProfiles>\n");
    x.push_str("        <scan:SettingProfile>\n");
    x.push_str("          <scan:ColorModes>\n");
    for m in ["RGB24", "Grayscale8", "BlackAndWhite1"] {
        x.push_str(&format!(
            "            <scan:ColorMode>{m}</scan:ColorMode>\n"
        ));
    }
    x.push_str("          </scan:ColorModes>\n");
    x.push_str("          <scan:ContentTypes>\n");
    for c in ["Text", "TextAndPhoto", "Photo"] {
        x.push_str(&format!(
            "            <pwg:ContentType>{c}</pwg:ContentType>\n"
        ));
    }
    x.push_str("          </scan:ContentTypes>\n");
    x.push_str("          <scan:DocumentFormats>\n");
    for f in [DocFormat::Pdf, DocFormat::Jpeg] {
        x.push_str(&format!(
            "            <pwg:DocumentFormat>{}</pwg:DocumentFormat>\n",
            f.mime()
        ));
    }
    for f in [DocFormat::Pdf, DocFormat::Jpeg] {
        x.push_str(&format!(
            "            <scan:DocumentFormatExt>{}</scan:DocumentFormatExt>\n",
            f.mime()
        ));
    }
    x.push_str("          </scan:DocumentFormats>\n");
    x.push_str("          <scan:SupportedResolutions>\n");
    x.push_str("            <scan:DiscreteResolutions>\n");
    for r in RESOLUTIONS {
        x.push_str("              <scan:DiscreteResolution>\n");
        x.push_str(&format!(
            "                <scan:XResolution>{r}</scan:XResolution>\n"
        ));
        x.push_str(&format!(
            "                <scan:YResolution>{r}</scan:YResolution>\n"
        ));
        x.push_str("              </scan:DiscreteResolution>\n");
    }
    x.push_str("            </scan:DiscreteResolutions>\n");
    x.push_str("          </scan:SupportedResolutions>\n");
    x.push_str("          <scan:ColorSpaces>\n");
    x.push_str("            <scan:ColorSpace>sRGB</scan:ColorSpace>\n");
    x.push_str("          </scan:ColorSpaces>\n");
    x.push_str("        </scan:SettingProfile>\n");
    x.push_str("      </scan:SettingProfiles>\n");
    x.push_str("      <scan:SupportedIntents>\n");
    for i in ["Document", "TextAndGraphic", "Photo"] {
        x.push_str(&format!("        <scan:Intent>{i}</scan:Intent>\n"));
    }
    x.push_str("      </scan:SupportedIntents>\n");
    x.push_str("      <scan:MaxOpticalXResolution>600</scan:MaxOpticalXResolution>\n");
    x.push_str("      <scan:MaxOpticalYResolution>600</scan:MaxOpticalYResolution>\n");
    x.push_str(&format!("    </scan:{tag}>\n"));
    x
}

/// `/eSCL/ScannerCapabilities`: the feeder single and (if the model can) double sided, 150 to 600 dpi, colour, grey
/// and black and white, PDF and JPEG, paper up to 216 x 360 mm. No flatbed.
pub fn capabilities(d: &Device) -> String {
    let mut x = String::from(HEAD);
    x.push_str(&format!(
        "<scan:ScannerCapabilities xmlns:scan=\"{SCAN_NS}\" xmlns:pwg=\"{PWG_NS}\">\n"
    ));
    x.push_str(&format!("  <pwg:Version>{VERSION}</pwg:Version>\n"));
    x.push_str(&format!(
        "  <pwg:MakeAndModel>{}</pwg:MakeAndModel>\n",
        esc(&d.make_and_model)
    ));
    x.push_str(&format!("  <scan:UUID>{}</scan:UUID>\n", esc(&d.uuid)));
    if let Some(icon) = &d.icon {
        x.push_str(&format!("  <scan:IconURI>{}</scan:IconURI>\n", esc(icon)));
    }
    x.push_str("  <scan:Adf>\n");
    x.push_str(&input_caps("AdfSimplexInputCaps"));
    if d.duplex {
        x.push_str(&input_caps("AdfDuplexInputCaps"));
    }
    x.push_str(&format!(
        "    <scan:FeederCapacity>{FEEDER_CAPACITY}</scan:FeederCapacity>\n"
    ));
    x.push_str("    <scan:AdfOptions>\n");
    x.push_str("      <scan:AdfOption>DetectPaperLoaded</scan:AdfOption>\n");
    if d.duplex {
        x.push_str("      <scan:AdfOption>Duplex</scan:AdfOption>\n");
    }
    x.push_str("    </scan:AdfOptions>\n");
    x.push_str("  </scan:Adf>\n");
    x.push_str("</scan:ScannerCapabilities>\n");
    x
}

/// The scanner's state as eSCL names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Ready for a job.
    Idle,
    /// A scan runs (an eSCL job's, or one from the button or the app).
    Processing,
    /// Not reachable for Lectoscan: asleep, off, or held by another program or computer.
    Stopped,
}

/// The feeder's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Adf {
    Loaded,
    Empty,
    Jam,
}

/// A job's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Processing,
    Completed,
    Canceled,
    Aborted,
}

/// One job in the status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobInfo {
    pub uuid: String,
    /// Seconds since it was made.
    pub age: u64,
    pub images_completed: usize,
    pub images_to_transfer: usize,
    pub state: JobState,
    /// The PWG reason, such as `JobScanning` or `JobCompletedSuccessfully`.
    pub reason: &'static str,
}

/// What `/eSCL/ScannerStatus` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    /// `None` when not known yet.
    pub adf: Option<Adf>,
    /// Newest first.
    pub jobs: Vec<JobInfo>,
}

/// `/eSCL/ScannerStatus`.
pub fn status(s: &Status) -> String {
    let mut x = String::from(HEAD);
    x.push_str(&format!(
        "<scan:ScannerStatus xmlns:scan=\"{SCAN_NS}\" xmlns:pwg=\"{PWG_NS}\">\n"
    ));
    x.push_str(&format!("  <pwg:Version>{VERSION}</pwg:Version>\n"));
    let state = match s.state {
        State::Idle => "Idle",
        State::Processing => "Processing",
        State::Stopped => "Stopped",
    };
    x.push_str(&format!("  <pwg:State>{state}</pwg:State>\n"));
    if let Some(adf) = s.adf {
        let adf = match adf {
            Adf::Loaded => "ScannerAdfLoaded",
            Adf::Empty => "ScannerAdfEmpty",
            Adf::Jam => "ScannerAdfJam",
        };
        x.push_str(&format!("  <scan:AdfState>{adf}</scan:AdfState>\n"));
    }
    if !s.jobs.is_empty() {
        x.push_str("  <scan:Jobs>\n");
        for j in &s.jobs {
            let state = match j.state {
                JobState::Processing => "Processing",
                JobState::Completed => "Completed",
                JobState::Canceled => "Canceled",
                JobState::Aborted => "Aborted",
            };
            x.push_str("    <scan:JobInfo>\n");
            x.push_str(&format!(
                "      <pwg:JobUri>/eSCL/ScanJobs/{}</pwg:JobUri>\n",
                esc(&j.uuid)
            ));
            x.push_str(&format!(
                "      <pwg:JobUuid>{}</pwg:JobUuid>\n",
                esc(&j.uuid)
            ));
            x.push_str(&format!("      <scan:Age>{}</scan:Age>\n", j.age));
            x.push_str(&format!(
                "      <pwg:ImagesCompleted>{}</pwg:ImagesCompleted>\n",
                j.images_completed
            ));
            x.push_str(&format!(
                "      <pwg:ImagesToTransfer>{}</pwg:ImagesToTransfer>\n",
                j.images_to_transfer
            ));
            x.push_str(&format!("      <pwg:JobState>{state}</pwg:JobState>\n"));
            x.push_str("      <pwg:JobStateReasons>\n");
            x.push_str(&format!(
                "        <pwg:JobStateReason>{}</pwg:JobStateReason>\n",
                j.reason
            ));
            x.push_str("      </pwg:JobStateReasons>\n");
            x.push_str("    </scan:JobInfo>\n");
        }
        x.push_str("  </scan:Jobs>\n");
    }
    x.push_str("</scan:ScannerStatus>\n");
    x
}

/// What a job delivers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocFormat {
    /// One JPEG per page.
    Jpeg,
    /// One PDF with every page (and a text layer where text recognition is there).
    Pdf,
}

impl DocFormat {
    pub fn mime(self) -> &'static str {
        match self {
            DocFormat::Jpeg => "image/jpeg",
            DocFormat::Pdf => "application/pdf",
        }
    }
}

/// A client's scan settings, as far as they matter here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    pub format: DocFormat,
    pub mode: ColorMode,
    /// One of [`RESOLUTIONS`].
    pub dpi: u16,
    pub duplex: bool,
    /// The client asked for a photo (intent or content type).
    pub photo: bool,
}

/// Why scan settings are refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Not readable as scan settings: HTTP 400.
    Malformed(String),
    /// Readable, but asking for what is not offered (the flatbed, another format): HTTP 409.
    Unsupported(String),
}

/// The text of the first element with this local name, trimmed.
fn text_of<'a>(doc: &'a roxmltree::Document, name: &str) -> Option<&'a str> {
    doc.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == name)
        .and_then(|n| n.text())
        .map(str::trim)
}

/// The offered resolution for `asked` dpi: the smallest that is at least as fine, else the
/// finest.
pub fn resolution(asked: u32) -> u16 {
    RESOLUTIONS
        .iter()
        .copied()
        .find(|r| u32::from(*r) >= asked)
        .unwrap_or(RESOLUTIONS[RESOLUTIONS.len() - 1])
}

/// Reads `ScanSettings`. Missing values take the defaults: feeder, JPEG, colour, 300 dpi, single
/// sided. The scan region is not used: every page is cut to its paper.
pub fn parse_settings(body: &str) -> Result<Request, Refusal> {
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        ..roxmltree::ParsingOptions::default()
    };
    let doc = roxmltree::Document::parse_with_options(body, opts)
        .map_err(|e| Refusal::Malformed(e.to_string()))?;
    if doc.root_element().tag_name().name() != "ScanSettings" {
        return Err(Refusal::Malformed("no ScanSettings element".to_owned()));
    }
    match text_of(&doc, "InputSource") {
        None | Some("Feeder") => {}
        Some(other) => {
            return Err(Refusal::Unsupported(format!(
                "input source {other}: only the feeder"
            )));
        }
    }
    // the extended format wins: older clients name only a basic one there
    let format =
        match text_of(&doc, "DocumentFormatExt").or_else(|| text_of(&doc, "DocumentFormat")) {
            None | Some("image/jpeg") => DocFormat::Jpeg,
            Some("application/pdf") => DocFormat::Pdf,
            Some(other) => {
                return Err(Refusal::Unsupported(format!("document format {other}")));
            }
        };
    let mode = match text_of(&doc, "ColorMode") {
        None => ColorMode::Color,
        Some(m) if m.starts_with("RGB") => ColorMode::Color,
        Some(m) if m.starts_with("Grayscale") => ColorMode::Gray,
        Some(m) if m.starts_with("BlackAndWhite") => ColorMode::BlackWhite,
        Some(other) => return Err(Refusal::Unsupported(format!("colour mode {other}"))),
    };
    let dpi = match text_of(&doc, "XResolution").or_else(|| text_of(&doc, "YResolution")) {
        None => DEFAULT_DPI,
        Some(r) => resolution(
            r.parse()
                .map_err(|_| Refusal::Malformed(format!("resolution {r}")))?,
        ),
    };
    let duplex = matches!(text_of(&doc, "Duplex"), Some("true" | "1"));
    let photo =
        text_of(&doc, "Intent") == Some("Photo") || text_of(&doc, "ContentType") == Some("Photo");
    Ok(Request {
        format,
        mode,
        dpi,
        duplex,
        photo,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> Device {
        Device {
            make_and_model: "ScanSnap iX1600 (Lectoscan)".to_owned(),
            uuid: "4f1c2d3e-0000-4000-8000-00000000abcd".to_owned(),
            icon: Some("http://lectoscan-test.local:8080/eSCL/icon.png".to_owned()),
            duplex: true,
        }
    }

    /// Compares `actual` with the snapshot `name` in `tests/snapshots` (line ends normalised,
    /// so it holds on any checkout); `LECTOSCAN_BLESS=1` writes it instead.
    fn snapshot(name: &str, actual: &str) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("snapshots")
            .join(name);
        if std::env::var_os("LECTOSCAN_BLESS").is_some() {
            std::fs::write(&path, actual).unwrap();
            return;
        }
        let expected = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\r\n", "\n");
        assert_eq!(actual, expected, "snapshot {name}");
    }

    #[test]
    fn capabilities_snapshot() {
        snapshot("capabilities.xml", &capabilities(&device()));
    }

    #[test]
    fn status_snapshot() {
        let s = Status {
            state: State::Processing,
            adf: Some(Adf::Loaded),
            jobs: vec![
                JobInfo {
                    uuid: "00000000-0000-4000-8000-000000000002".to_owned(),
                    age: 3,
                    images_completed: 1,
                    images_to_transfer: 2,
                    state: JobState::Processing,
                    reason: "JobScanning",
                },
                JobInfo {
                    uuid: "00000000-0000-4000-8000-000000000001".to_owned(),
                    age: 60,
                    images_completed: 4,
                    images_to_transfer: 0,
                    state: JobState::Completed,
                    reason: "JobCompletedSuccessfully",
                },
            ],
        };
        snapshot("status.xml", &status(&s));
    }

    /// The child element names of `node`, in order.
    fn children<'a>(node: roxmltree::Node<'a, 'a>) -> Vec<&'a str> {
        node.children()
            .filter(|n| n.is_element())
            .map(|n| n.tag_name().name())
            .collect()
    }

    fn child<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> roxmltree::Node<'a, 'a> {
        node.children()
            .find(|n| n.is_element() && n.tag_name().name() == name)
            .unwrap_or_else(|| panic!("{name} missing"))
    }

    #[test]
    fn capabilities_have_the_schema_shape() {
        let x = capabilities(&Device {
            make_and_model: "A & B <scanner>".to_owned(),
            ..device()
        });
        let doc = roxmltree::Document::parse(&x).unwrap();
        let root = doc.root_element();
        assert_eq!(root.tag_name().name(), "ScannerCapabilities");
        assert_eq!(root.tag_name().namespace(), Some(SCAN_NS));
        assert_eq!(
            children(root),
            ["Version", "MakeAndModel", "UUID", "IconURI", "Adf"]
        );
        assert_eq!(child(root, "Version").tag_name().namespace(), Some(PWG_NS));
        assert_eq!(child(root, "MakeAndModel").text(), Some("A & B <scanner>"));
        let adf = child(root, "Adf");
        assert_eq!(
            children(adf),
            [
                "AdfSimplexInputCaps",
                "AdfDuplexInputCaps",
                "FeederCapacity",
                "AdfOptions"
            ]
        );
        for caps in ["AdfSimplexInputCaps", "AdfDuplexInputCaps"] {
            let c = child(adf, caps);
            assert_eq!(
                children(c),
                [
                    "MinWidth",
                    "MaxWidth",
                    "MinHeight",
                    "MaxHeight",
                    "MaxScanRegions",
                    "SettingProfiles",
                    "SupportedIntents",
                    "MaxOpticalXResolution",
                    "MaxOpticalYResolution"
                ]
            );
            let profile = child(child(c, "SettingProfiles"), "SettingProfile");
            assert_eq!(
                children(profile),
                [
                    "ColorModes",
                    "ContentTypes",
                    "DocumentFormats",
                    "SupportedResolutions",
                    "ColorSpaces"
                ]
            );
            let res: Vec<(u16, u16)> = child(
                child(profile, "SupportedResolutions"),
                "DiscreteResolutions",
            )
            .children()
            .filter(|n| n.is_element())
            .map(|r| {
                let v = |n| child(r, n).text().unwrap().parse::<u16>().unwrap();
                (v("XResolution"), v("YResolution"))
            })
            .collect();
            assert_eq!(res, [(150, 150), (200, 200), (300, 300), (600, 600)]);
            // 216 x 360 mm in 1/300 inch
            let mm = |n: &str| {
                f64::from(child(c, n).text().unwrap().parse::<u32>().unwrap()) / 300.0 * 25.4
            };
            assert!((mm("MaxWidth") - 216.0).abs() < 0.1);
            assert!((mm("MaxHeight") - 360.0).abs() < 0.1);
        }
        // nothing else than the feeder
        assert!(
            !doc.descendants()
                .any(|n| n.tag_name().name() == "Platen" || n.tag_name().name() == "Camera")
        );
    }

    #[test]
    fn status_has_the_schema_shape() {
        let x = status(&Status {
            state: State::Idle,
            adf: None,
            jobs: Vec::new(),
        });
        let doc = roxmltree::Document::parse(&x).unwrap();
        let root = doc.root_element();
        assert_eq!(root.tag_name().name(), "ScannerStatus");
        assert_eq!(root.tag_name().namespace(), Some(SCAN_NS));
        assert_eq!(children(root), ["Version", "State"]);
        assert_eq!(child(root, "State").tag_name().namespace(), Some(PWG_NS));
        assert_eq!(child(root, "State").text(), Some("Idle"));
    }

    const SETTINGS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<scan:ScanSettings xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm">
  <pwg:Version>2.63</pwg:Version>
  <scan:Intent>Document</scan:Intent>
  <pwg:ScanRegions pwg:MustHonor="false">
    <pwg:ScanRegion>
      <pwg:ContentRegionUnits>escl:ThreeHundredthsOfInches</pwg:ContentRegionUnits>
      <pwg:XOffset>0</pwg:XOffset>
      <pwg:YOffset>0</pwg:YOffset>
      <pwg:Width>2480</pwg:Width>
      <pwg:Height>3508</pwg:Height>
    </pwg:ScanRegion>
  </pwg:ScanRegions>
  <pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat>
  <scan:DocumentFormatExt>application/pdf</scan:DocumentFormatExt>
  <pwg:InputSource>Feeder</pwg:InputSource>
  <scan:ColorMode>Grayscale8</scan:ColorMode>
  <scan:XResolution>300</scan:XResolution>
  <scan:YResolution>300</scan:YResolution>
  <scan:Duplex>true</scan:Duplex>
</scan:ScanSettings>"#;

    #[test]
    fn reads_scan_settings() {
        assert_eq!(
            parse_settings(SETTINGS),
            Ok(Request {
                format: DocFormat::Pdf,
                mode: ColorMode::Gray,
                dpi: 300,
                duplex: true,
                photo: false,
            })
        );
    }

    #[test]
    fn missing_values_take_the_defaults() {
        let x = format!("<scan:ScanSettings xmlns:scan=\"{SCAN_NS}\"/>");
        assert_eq!(
            parse_settings(&x),
            Ok(Request {
                format: DocFormat::Jpeg,
                mode: ColorMode::Color,
                dpi: 300,
                duplex: false,
                photo: false,
            })
        );
    }

    #[test]
    fn photos_black_and_white_and_odd_resolutions() {
        let x = SETTINGS
            .replace("Grayscale8", "BlackAndWhite1")
            .replace(">300<", ">250<")
            .replace("Document", "Photo")
            .replace("<scan:Duplex>true", "<scan:Duplex>false");
        let r = parse_settings(&x).unwrap();
        assert_eq!(r.mode, ColorMode::BlackWhite);
        assert_eq!(r.dpi, 300);
        assert!(r.photo);
        assert!(!r.duplex);
        assert_eq!(resolution(75), 150);
        assert_eq!(resolution(1200), 600);
    }

    #[test]
    fn refuses_what_is_not_offered() {
        let flatbed = SETTINGS.replace(">Feeder<", ">Platen<");
        assert!(matches!(
            parse_settings(&flatbed),
            Err(Refusal::Unsupported(_))
        ));
        let png = SETTINGS.replace("application/pdf", "image/png");
        assert!(matches!(parse_settings(&png), Err(Refusal::Unsupported(_))));
        assert!(matches!(
            parse_settings("<nope/>"),
            Err(Refusal::Malformed(_))
        ));
        assert!(matches!(
            parse_settings("not xml"),
            Err(Refusal::Malformed(_))
        ));
        // no entities from a DTD
        let dtd = "<!DOCTYPE x [<!ENTITY a \"b\">]><ScanSettings>&a;</ScanSettings>";
        assert!(matches!(parse_settings(dtd), Err(Refusal::Malformed(_))));
    }
}
