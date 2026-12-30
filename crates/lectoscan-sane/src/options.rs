//! Which of a device's settings mean what: every driver names its sources and modes its own way.

use lectoscan_net::Error;

use crate::device::{Constraint, Device, Kind, Opt, Unit, Value};

/// The largest paper the scan takes. The scanner does not say where a sheet ends, so a larger
/// one than chosen is cut off, and a smaller one gets a margin.
#[cfg_attr(target_os = "linux", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Paper {
    #[default]
    A4,
    Letter,
    Legal,
    /// All the scanner can read.
    Full,
}

impl Paper {
    /// Width and height in millimetres.
    fn size(self) -> Option<(f64, f64)> {
        match self {
            Paper::A4 => Some((210.0, 297.0)),
            Paper::Letter => Some((215.9, 279.4)),
            Paper::Legal => Some((215.9, 355.6)),
            Paper::Full => None,
        }
    }
}

/// Where the paper lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Feeder { duplex: bool },
    Glass,
}

/// What a name in the `source` list means; `None` for film, slides and back sides alone.
pub(crate) fn source(name: &str) -> Option<Source> {
    let n = name.to_lowercase();
    let has = |w: &str| n.contains(w);
    if [
        "transparen",
        "negative",
        "slide",
        "film",
        "tpu",
        "card",
        "tma",
    ]
    .iter()
    .any(|w| has(w))
    {
        return None;
    }
    if has("duplex") || has("both sides") {
        return Some(Source::Feeder { duplex: true });
    }
    // "Simplex" alone is the feeder's one side, beside "Duplex"
    if has("adf") || has("feeder") || has("simplex") {
        return (!has("back") && !has("rear")).then_some(Source::Feeder { duplex: false });
    }
    (has("flatbed") || has("platen") || has("glass") || n == "fb" || n == "normal")
        .then_some(Source::Glass)
}

fn texts(o: &Opt) -> &[String] {
    match &o.constraint {
        Constraint::Texts(t) => t,
        _ => &[],
    }
}

fn find<'a>(all: &'a [Opt], names: &[&str]) -> Option<&'a Opt> {
    names.iter().find_map(|n| {
        // some drivers write `adf_mode`
        let same = |o: &&Opt| o.usable && o.name.replace('_', "-") == *n;
        all.iter().find(same)
    })
}

/// How both sides are chosen when it is not a source of its own.
fn duplex_switch(all: &[Opt]) -> Option<(&Opt, Value, Value)> {
    if let Some(o) = find(all, &["duplex", "adf-duplex"])
        && o.kind == Kind::Bool
    {
        return Some((o, Value::Bool(true), Value::Bool(false)));
    }
    let o = find(all, &["adf-mode", "duplex"])?;
    let named = |w: &str| {
        texts(o)
            .iter()
            .find(|t| t.to_lowercase().contains(w))
            .map(|t| Value::Text(t.clone()))
    };
    Some((o, named("duplex")?, named("simplex")?))
}

/// The sources of a device: a scanner without a choice has one, a feeder if its driver has a
/// setting for both sides, else the glass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Sources {
    /// The feeder's names for one side and for both sides.
    pub front: Option<String>,
    pub duplex: Option<String>,
    pub glass: Option<String>,
    /// Both sides are switched on by another setting.
    pub switch: bool,
    /// There is nothing to choose.
    pub fixed: bool,
}

impl Sources {
    pub fn of(d: &mut dyn Device) -> Sources {
        let all = d.options();
        let mut s = Sources::default();
        for name in find(&all, &["source", "doc-source"]).map_or(&[][..], |o| texts(o)) {
            let slot = match source(name) {
                Some(Source::Feeder { duplex: true }) => &mut s.duplex,
                Some(Source::Feeder { duplex: false }) => &mut s.front,
                Some(Source::Glass) => &mut s.glass,
                None => continue,
            };
            slot.get_or_insert_with(|| name.clone());
        }
        s.fixed = !s.feeder() && s.glass.is_none();
        // the switch may only be there while the feeder is chosen
        if let Some(name) = s.front.clone()
            && s.duplex.is_none()
        {
            let _ = choose(d, &["source", "doc-source"], &Value::Text(name));
        }
        s.switch = duplex_switch(&d.options()).is_some();
        s
    }

    pub fn feeder(&self) -> bool {
        self.front.is_some() || self.duplex.is_some()
    }

    pub fn both_sides(&self) -> bool {
        self.duplex.is_some() || (self.switch && (self.feeder() || self.fixed))
    }

    /// The places to scan from, in this order: the feeder first, the glass when it is empty.
    pub fn order(&self, both_sides: bool) -> Vec<Source> {
        let duplex = both_sides && self.both_sides();
        if self.fixed {
            // a scanner that feeds without saying so ends by itself after the last sheet
            return vec![if self.switch {
                Source::Feeder { duplex }
            } else {
                Source::Glass
            }];
        }
        let mut order = Vec::new();
        if self.feeder() {
            order.push(Source::Feeder { duplex });
        }
        if self.glass.is_some() {
            order.push(Source::Glass);
        }
        order
    }

    /// The name to choose; one that reads both sides also when only fronts are wanted and there
    /// is no other.
    fn name(&self, source: Source) -> Option<&String> {
        match source {
            Source::Glass => self.glass.as_ref(),
            Source::Feeder { duplex: true } => self.duplex.as_ref().or(self.front.as_ref()),
            Source::Feeder { duplex: false } => self.front.as_ref().or(self.duplex.as_ref()),
        }
    }

    /// Whether `source` really brings fronts and backs in turn.
    pub fn brings_backs(&self, source: Source) -> bool {
        match source {
            Source::Glass => false,
            Source::Feeder { duplex: true } => true,
            Source::Feeder { duplex: false } => self.front.is_none() && self.duplex.is_some(),
        }
    }
}

/// Sets the first of `names` the device has.
fn choose(d: &mut dyn Device, names: &[&str], value: &Value) -> Result<bool, Error> {
    let all = d.options();
    let Some(o) = find(&all, names) else {
        return Ok(false);
    };
    d.set(o, value).map_err(|e| e.into_error())?;
    Ok(true)
}

/// The colour mode's name: colour if there is one, else grey.
pub(crate) fn mode(names: &[String]) -> Option<&String> {
    let with = |w: &[&str]| {
        names
            .iter()
            .find(|n| w.iter().any(|w| n.to_lowercase().contains(w)))
    };
    with(&["color", "colour"]).or_else(|| with(&["gray", "grey"]))
}

/// The resolution to scan at for `dpi`: the same, else the next higher one (the page is made
/// smaller then), else the highest.
pub(crate) fn resolution(c: &Constraint, dpi: f64) -> f64 {
    match c {
        Constraint::Range { min, max, step } => {
            let steps = if *step > 0.0 {
                ((dpi - min) / step - 1e-6).ceil().max(0.0) * step + min
            } else {
                dpi
            };
            steps.clamp(*min, *max)
        }
        Constraint::Numbers(n) => n
            .iter()
            .copied()
            .filter(|n| *n >= dpi)
            .min_by(f64::total_cmp)
            .or_else(|| n.iter().copied().max_by(f64::total_cmp))
            .unwrap_or(dpi),
        _ => dpi,
    }
}

/// The largest and smallest value an option takes.
fn limits(o: &Opt) -> Option<(f64, f64)> {
    match &o.constraint {
        Constraint::Range { min, max, .. } => Some((*min, *max)),
        Constraint::Numbers(n) => Some((
            n.iter().copied().min_by(f64::total_cmp)?,
            n.iter().copied().max_by(f64::total_cmp)?,
        )),
        _ => None,
    }
}

/// Sets an edge of the scan area, in millimetres, within what the scanner takes. `None`: as far
/// as it goes. Drivers without the setting, or that refuse, keep their own.
fn edge(d: &mut dyn Device, name: &str, mm: Option<f64>, dpi: f64) {
    let all = d.options();
    let Some(o) = find(&all, &[name]) else { return };
    let Some((min, max)) = limits(o) else { return };
    let value = match (mm, o.unit) {
        (None, _) => max,
        (Some(v), Unit::Pixel) => v / 25.4 * dpi,
        (Some(v), _) => v,
    };
    let _ = d.set(o, &Value::Number(value.clamp(min, max)));
}

/// Prepares a scan from `source`; gives the resolution it will really have.
pub(crate) fn prepare(
    d: &mut dyn Device,
    sources: &Sources,
    source: Source,
    dpi: u16,
    paper: Paper,
) -> Result<f64, Error> {
    if let Some(name) = sources.name(source) {
        choose(d, &["source", "doc-source"], &Value::Text(name.clone()))?;
    }
    if let Source::Feeder { duplex } = source
        && sources.switch
    {
        let all = d.options();
        if let Some((o, on, off)) = duplex_switch(&all) {
            d.set(o, if duplex { &on } else { &off })
                .map_err(|e| e.into_error())?;
        }
    }
    let all = d.options();
    if let Some(o) = find(&all, &["mode"])
        && let Some(m) = mode(texts(o))
    {
        d.set(o, &Value::Text(m.clone()))
            .map_err(|e| e.into_error())?;
    }
    // not every driver has a choice here, and 8 is what all of them start with
    let _ = choose(d, &["depth"], &Value::Number(8.0));
    let mut real = f64::from(dpi);
    for name in ["resolution", "x-resolution", "y-resolution"] {
        let all = d.options();
        let Some(o) = find(&all, &[name]) else {
            continue;
        };
        let wanted = resolution(&o.constraint, f64::from(dpi));
        d.set(o, &Value::Number(wanted))
            .map_err(|e| e.into_error())?;
        real = d.number(o).filter(|n| *n >= 1.0).unwrap_or(wanted);
    }
    let size = paper.size();
    let (width, height) = (size.map(|s| s.0), size.map(|s| s.1));
    // the paper before the area on it: it limits the area
    edge(d, "page-width", width, real);
    edge(d, "page-height", height, real);
    edge(d, "tl-x", Some(0.0), real);
    edge(d, "tl-y", Some(0.0), real);
    edge(d, "br-x", width, real);
    edge(d, "br-y", height, real);
    Ok(real)
}
