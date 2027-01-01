//! A network scanner of any maker through AirScan (eSCL).

use lectoscan_airscan::{Area, Capabilities, Input, Resolutions, Scanner, Source};
use lectoscan_net::{Error, Inquiry, Model, ScanSettings, Stop};

use crate::sane::model_of;
use crate::{Abilities, Background, OnPage, Other, Releasing, Scanning, Telling};

pub struct AirScanLink {
    scanner: Scanner,
    area: Area,
    model: &'static Model,
    device: Inquiry,
    on_glass: bool,
}

fn abilities(c: &Capabilities) -> Abilities {
    // what every place to scan from takes: which one it will be shows when the scan starts, and
    // the pages are prepared at the resolution asked for
    let mut lists = [&c.feeder, &c.both_sides, &c.glass]
        .into_iter()
        .flatten()
        .map(|i| i.resolutions.list());
    let mut dpis = lists.next().unwrap_or_default();
    dpis.retain(|d| *d >= 100);
    for l in lists {
        if dpis.iter().any(|d| l.contains(d)) {
            dpis.retain(|d| l.contains(d));
        }
    }
    let feeder = c.feeder.is_some() || c.both_sides.is_some();
    Abilities {
        glass: c.glass.is_some(),
        feeder,
        both_sides: c.both_sides.is_some(),
        dpis: dpis.into(),
        // eSCL has no word for it
        button: false,
        tells_paper: feeder,
        counters: false,
        background: Background::Unknown,
    }
}

/// What a scanner says about itself; its UUID stays out.
fn tells(c: &Capabilities) -> Vec<String> {
    let mut lines = vec![format!("{}, AirScan (eSCL) {}", c.name, c.version)];
    let places: [(&str, &Option<Input>); 3] = [
        ("glass", &c.glass),
        ("feeder", &c.feeder),
        ("feeder, both sides", &c.both_sides),
    ];
    for (place, input) in places {
        let Some(i) = input else {
            lines.push(format!("{place}: no"));
            continue;
        };
        let mm = |n: u32| (f64::from(n) * 25.4 / 300.0).round();
        let dpis = match &i.resolutions {
            Resolutions::List(l) => format!("{l:?} dpi"),
            Resolutions::Range { min, max, step } => {
                format!("{min} to {max} dpi in steps of {step}")
            }
        };
        let kinds = [(i.color, "colour"), (i.gray, "grey"), (i.jpeg, "JPEG")];
        let kinds: Vec<&str> = kinds.iter().filter(|k| k.0).map(|k| k.1).collect();
        lines.push(format!(
            "{place}: {} x {} mm, {dpis}, {}",
            mm(i.max_width),
            mm(i.max_height),
            kinds.join(", ")
        ));
    }
    lines
}

impl AirScanLink {
    /// Asks the scanner at `address` what it can do; `label` is what people see.
    pub async fn open(address: &str, label: &str, area: Area) -> Result<AirScanLink, Error> {
        let scanner = Scanner::open(address).await?;
        let c = scanner.capabilities();
        let label = if label.is_empty() { &c.name } else { label };
        Ok(AirScanLink {
            model: model_of(label, c.both_sides.is_some()),
            device: Inquiry {
                vendor: String::new(),
                product: label.to_owned(),
                revision: String::new(),
            },
            area,
            scanner,
            on_glass: false,
        })
    }
}

impl Other for AirScanLink {
    fn model(&self) -> &'static Model {
        self.model
    }

    fn device(&self) -> &Inquiry {
        &self.device
    }

    fn tells(&self) -> Vec<String> {
        tells(self.scanner.capabilities())
    }

    fn abilities(&self) -> Abilities {
        abilities(self.scanner.capabilities())
    }

    fn scan_until<'a>(
        &'a mut self,
        settings: ScanSettings,
        stop: &'a Stop,
        on_page: OnPage<'a>,
    ) -> Scanning<'a> {
        Box::pin(async move {
            let r = self.scanner.scan_until(settings, self.area, stop, on_page);
            self.on_glass = r.await? == Source::Glass;
            Ok(())
        })
    }

    fn release(&mut self) -> Releasing<'_> {
        Box::pin(self.scanner.release())
    }

    fn on_glass(&self) -> bool {
        self.on_glass
    }

    fn paper_loaded(&mut self) -> Telling<'_> {
        Box::pin(self.scanner.paper_loaded())
    }
}

#[cfg(test)]
mod tests {
    use lectoscan_airscan::{Input, Resolutions};

    use super::*;

    #[test]
    fn a_printer_says_what_it_can_do() {
        let input = |dpis: &[u16]| Input {
            max_width: 2550,
            max_height: 3508,
            resolutions: Resolutions::List(dpis.to_vec()),
            color: true,
            gray: true,
            jpeg: true,
        };
        let mut c = Capabilities {
            name: "Made-up Jet".into(),
            version: "2.6".into(),
            uuid: String::new(),
            glass: Some(input(&[75, 300, 1200])),
            feeder: Some(input(&[75, 200, 300])),
            both_sides: None,
        };
        let a = abilities(&c);
        assert!(a.glass && a.feeder && !a.both_sides && !a.button && a.worth_asking());
        assert_eq!(*a.dpis, [300], "what feeder and glass take");
        assert_eq!(a.nearest_dpi(600), 300);
        c.feeder = None;
        let a = abilities(&c);
        assert!(
            a.glass && !a.worth_asking(),
            "nothing to look for on a glass"
        );
        assert_eq!(*a.dpis, [300, 1200]);
    }
}
