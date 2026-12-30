//! A view's **layout keys**: the per-layout settings that live beside
//! `type` and `name` in the view's own map.
//!
//! The published documentation calls these unpublished, so every key, widget,
//! range and default here is observed — read two ways that agreed, off each
//! registration's `options()` table (`plugin.getRegistrations()`) and off the
//! file after driving the real "Configure view" page:
//!
//! | Layout | Key | Control | Values / range | Default |
//! | --- | --- | --- | --- | --- |
//! | `table` | `rowHeight` | dropdown | `""` Short, `medium`, `tall`, `extra` | `""` (absent) |
//! | `table` | `columnSize` | a header drag | property id to integer px | absent |
//! | `cards` | `cardSize` | slider | 50 to 800 step 10 | 200 |
//! | `cards`, `kanban` | `image` | property picker | a qualified property id | absent |
//! | `cards`, `kanban` | `imageFit` | dropdown | `""` Cover, `contain` | `""` (absent) |
//! | `cards` | `imageAspectRatio` | slider | 0.25 to 2.5 step 0.05 | 1 |
//! | `kanban` | `columnWidth` | slider | 200 to 500 step 10 | 280 |
//! | `kanban` | `imageAspectRatio` | slider | 0.25 to 2.5 step 0.05 | 0.5 |
//! | `list` | `markers` | dropdown | `bullet`, `number`, `none` | `bullet` |
//! | `list` | `separator` | text | any string | `", "` |
//! | `list` | `indentProperties` | toggle | `true`, `false` | `false` (absent) |
//! | `chart` | `chartType` | dropdown | `bar`, `line`, `pie` | `bar` (absent) |
//! | `chart` | `x` | property picker | a qualified property id | absent |
//! | `chart` | `y` | property picker | a qualified property id | absent |
//! | `chart` | `aggregate` | dropdown | `sum`, `mean`, `count`, `min`, `max` | `sum` (absent) |
//!
//! The `chart` row is painit's own layout rather than an Obsidian
//! registration; it follows the same preserved-key rules as the rest.
//!
//! Two rules decide how this module behaves, and both are observed:
//!
//! - **A layout change keeps the old layout's keys.** Picking Kanban for a
//!   list view rewrote `type` and left `markers: number` and
//!   `separator: "; "` in place, so [`set_kind`] touches nothing but `kind`
//!   and reading a layout ignores every key that is not its own.
//! - **A layout key is a preserved key.** `View::preserved` is written last,
//!   in file order, which is why a layout key the UI wrote lands after a
//!   plugin's unknown key; inserting into that map is therefore all a setter
//!   has to do to match the reference byte order.
//!
//! The reader never clamps and never rejects: a hand-written `cardSize: 4000`
//! is what the file says, and the reference slider is the only thing that
//! bounds one. The setters clamp to the slider's range, because that is the
//! control whose writes were observed.
//!
//! The list layout's "Indent properties" toggle writes
//! [`INDENT_PROPERTIES_KEY`], `indentProperties`, as a boolean: `true` when
//! turned on and `false` when turned off, the key kept rather than dropped.

use crate::bases::base::{Base, PropertyConfig, View, written_id};
use indexmap::IndexMap;
use serde_yaml_ng::{Mapping, Value};

use crate::bases::table::qualified_id;

/// The layouts painit registers, in the order the Configure view page's Layout
/// combobox offers them: the name, the label and the `lucide-*` icon of each.
/// The first four are Obsidian's own registrations; `chart` is painit's.
pub const LAYOUTS: &[(&str, &str, &str)] = &[
    ("table", "Table", "table"),
    ("cards", "Cards", "layout-grid"),
    ("list", "List", "list"),
    ("kanban", "Kanban", "kanban-square"),
    ("chart", "Chart", "chart-column"),
];

/// The key the list layout's "Indent properties" toggle writes.
pub const INDENT_PROPERTIES_KEY: &str = "indentProperties";

/// The label for a layout, when it is one of the four registered.
pub fn kind_label(kind: &str) -> Option<&'static str> {
    LAYOUTS
        .iter()
        .find(|(k, ..)| *k == kind)
        .map(|(_, l, _)| *l)
}

/// The `lucide-*` icon of a layout, without the `lucide-` prefix, as
/// [`crate::bases::layout::LAYOUTS`] records it.
pub fn kind_icon(kind: &str) -> Option<&'static str> {
    LAYOUTS.iter().find(|(k, ..)| *k == kind).map(|(.., i)| *i)
}

// ---------------------------------------------------------------------------
// The layouts
// ---------------------------------------------------------------------------

/// A view's layout and the keys that layout reads.
///
/// `Unknown` is a `type` outside the registered ones. The file still parses
/// and the type is kept; the view draws "Unknown view type: x" and no rows,
/// which is [`crate::bases::Table::unknown_kind`].
#[derive(Debug, Clone, PartialEq)]
pub enum Layout {
    Table(TableLayout),
    Cards(CardsLayout),
    List(ListLayout),
    Kanban(KanbanLayout),
    Chart(ChartLayout),
    Unknown(String),
}

impl Default for Layout {
    fn default() -> Layout {
        Layout::Table(TableLayout::default())
    }
}

impl Layout {
    /// Reads `view`'s layout off its `type` and its own keys.
    pub fn of(view: &View) -> Layout {
        match view.kind.as_str() {
            "table" => Layout::Table(TableLayout::of(view)),
            "cards" => Layout::Cards(CardsLayout::of(view)),
            "list" => Layout::List(ListLayout::of(view)),
            "kanban" => Layout::Kanban(KanbanLayout::of(view)),
            "chart" => Layout::Chart(ChartLayout::of(view)),
            other => Layout::Unknown(other.to_string()),
        }
    }

    /// The `type` this layout was read from.
    pub fn kind(&self) -> &str {
        match self {
            Layout::Table(_) => "table",
            Layout::Cards(_) => "cards",
            Layout::List(_) => "list",
            Layout::Kanban(_) => "kanban",
            Layout::Chart(_) => "chart",
            Layout::Unknown(k) => k,
        }
    }

    /// Whether this is one of the registered layouts.
    pub fn is_known(&self) -> bool {
        !matches!(self, Layout::Unknown(_))
    }
}

/// `chartType`: the kind of chart a chart view draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChartType {
    #[default]
    Bar,
    Line,
    Pie,
}

impl ChartType {
    /// The string the key carries. Bar is the default, so its key is absent.
    pub fn key(self) -> &'static str {
        match self {
            ChartType::Bar => "",
            ChartType::Line => "line",
            ChartType::Pie => "pie",
        }
    }

    /// The label a chart type dropdown shows.
    pub fn label(self) -> &'static str {
        match self {
            ChartType::Bar => "Bar",
            ChartType::Line => "Line",
            ChartType::Pie => "Pie",
        }
    }

    /// Every type, in the order the dropdown offers them.
    pub fn all() -> [ChartType; 3] {
        [ChartType::Bar, ChartType::Line, ChartType::Pie]
    }

    fn of(s: Option<&str>) -> ChartType {
        match s {
            Some("line") => ChartType::Line,
            Some("pie") => ChartType::Pie,
            _ => ChartType::Bar,
        }
    }
}

/// `aggregate`: how rows that share an x value combine into one point.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChartAggregate {
    #[default]
    Sum,
    Mean,
    Count,
    Min,
    Max,
}

impl ChartAggregate {
    /// The string the key carries. Sum is the default, so its key is absent.
    pub fn key(self) -> &'static str {
        match self {
            ChartAggregate::Sum => "",
            ChartAggregate::Mean => "mean",
            ChartAggregate::Count => "count",
            ChartAggregate::Min => "min",
            ChartAggregate::Max => "max",
        }
    }

    /// The label an aggregate dropdown shows.
    pub fn label(self) -> &'static str {
        match self {
            ChartAggregate::Sum => "Sum",
            ChartAggregate::Mean => "Mean",
            ChartAggregate::Count => "Count",
            ChartAggregate::Min => "Min",
            ChartAggregate::Max => "Max",
        }
    }

    /// Every aggregate, in the order the dropdown offers them.
    pub fn all() -> [ChartAggregate; 5] {
        [
            ChartAggregate::Sum,
            ChartAggregate::Mean,
            ChartAggregate::Count,
            ChartAggregate::Min,
            ChartAggregate::Max,
        ]
    }

    fn of(s: Option<&str>) -> ChartAggregate {
        match s {
            Some("mean" | "avg" | "average") => ChartAggregate::Mean,
            Some("count") => ChartAggregate::Count,
            Some("min") => ChartAggregate::Min,
            Some("max") => ChartAggregate::Max,
            _ => ChartAggregate::Sum,
        }
    }
}

/// The `chart` layout: one series built from a category (`x`) and a numeric
/// property (`y`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChartLayout {
    pub chart_type: ChartType,
    /// `x`: the property whose values label the points. Absent means the
    /// view's `groupBy` property, or the first column.
    pub x: Option<String>,
    /// `y`: the numeric property to plot. Absent means the first numeric
    /// column, or a count of rows when there is none.
    pub y: Option<String>,
    /// `aggregate`: how rows that share an x value combine. Absent is `sum`.
    pub aggregate: ChartAggregate,
}

impl ChartLayout {
    pub fn of(view: &View) -> ChartLayout {
        ChartLayout {
            chart_type: ChartType::of(str_key(view, "chartType")),
            x: property_key(view, "x"),
            y: property_key(view, "y"),
            aggregate: ChartAggregate::of(str_key(view, "aggregate")),
        }
    }
}

/// How a cell's image is fitted into its box: `""` Cover (the default, and
/// the key is then absent) or `contain`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ImageFit {
    #[default]
    Cover,
    Contain,
}

impl ImageFit {
    /// The string the key carries. Cover is `""`, which is also what an
    /// absent key means.
    pub fn key(self) -> &'static str {
        match self {
            ImageFit::Cover => "",
            ImageFit::Contain => "contain",
        }
    }

    fn of(s: Option<&str>) -> ImageFit {
        match s {
            Some("contain") => ImageFit::Contain,
            _ => ImageFit::Cover,
        }
    }
}

/// `rowHeight`: `""` Short (the default, and the key is then absent),
/// `medium`, `tall` or `extra` (Extra tall).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RowHeight {
    #[default]
    Short,
    Medium,
    Tall,
    Extra,
}

impl RowHeight {
    /// The string the key carries; Short is `""`.
    pub fn key(self) -> &'static str {
        match self {
            RowHeight::Short => "",
            RowHeight::Medium => "medium",
            RowHeight::Tall => "tall",
            RowHeight::Extra => "extra",
        }
    }

    /// The label the Row height dropdown shows.
    pub fn label(self) -> &'static str {
        match self {
            RowHeight::Short => "Short",
            RowHeight::Medium => "Medium",
            RowHeight::Tall => "Tall",
            RowHeight::Extra => "Extra tall",
        }
    }

    /// Every step, in the order the dropdown offers them.
    pub fn all() -> [RowHeight; 4] {
        [
            RowHeight::Short,
            RowHeight::Medium,
            RowHeight::Tall,
            RowHeight::Extra,
        ]
    }

    /// How many times a Short row's height this step is.
    ///
    /// **Not verified**: `getRowBaseHeight()` and `getRowHeightMult()` are the
    /// functions that answer it, and their source was not read. One step per
    /// name is the plain reading.
    pub fn mult(self) -> f32 {
        match self {
            RowHeight::Short => 1.,
            RowHeight::Medium => 2.,
            RowHeight::Tall => 3.,
            RowHeight::Extra => 4.,
        }
    }

    fn of(s: Option<&str>) -> RowHeight {
        match s {
            Some("medium") => RowHeight::Medium,
            Some("tall") => RowHeight::Tall,
            Some("extra") => RowHeight::Extra,
            _ => RowHeight::Short,
        }
    }
}

/// `markers`: the bullet a list layout's row carries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Markers {
    #[default]
    Bullet,
    Number,
    None,
}

impl Markers {
    /// The string the key carries. Unlike the other dropdowns there is no
    /// empty value: the default `bullet` is spelled out.
    pub fn key(self) -> &'static str {
        match self {
            Markers::Bullet => "bullet",
            Markers::Number => "number",
            Markers::None => "none",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Markers::Bullet => "Bullet",
            Markers::Number => "Number",
            Markers::None => "None",
        }
    }

    pub fn all() -> [Markers; 3] {
        [Markers::Bullet, Markers::Number, Markers::None]
    }

    fn of(s: Option<&str>) -> Markers {
        match s {
            Some("number") => Markers::Number,
            Some("none") => Markers::None,
            _ => Markers::Bullet,
        }
    }
}

/// The `table` layout: `rowHeight` and `columnSize`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableLayout {
    pub row_height: RowHeight,
    /// `columnSize`: a property id to its width in px, as a header drag
    /// writes it (`columnSize:` / `  file.name: 232`). The ids are the ones
    /// `order` carries in memory, which is the qualified one; the map is kept
    /// exactly as the file has it, and [`TableLayout::width_of`] answers for
    /// either spelling.
    pub column_size: IndexMap<String, f64>,
}

impl TableLayout {
    pub fn of(view: &View) -> TableLayout {
        TableLayout {
            row_height: RowHeight::of(str_key(view, "rowHeight")),
            column_size: number_map(view, "columnSize"),
        }
    }

    /// The width `columnSize` gives `id`, when it names one above zero.
    ///
    /// `order` may say `status` while `columnSize` says `note.status`: the
    /// writer strips the namespace from `order` and a header drag writes
    /// the qualified id (see [`qualify`]). So the id is
    /// looked up qualified first and as written second, which also keeps a
    /// bare key a hand or an older version wrote.
    pub fn width_of(&self, id: &str) -> Option<f64> {
        self.column_size
            .get(&qualify(id))
            .or_else(|| self.column_size.get(id))
            .or_else(|| self.column_size.get(written_id(id)))
            .copied()
            .filter(|w| *w > 0.)
    }
}

/// The `cards` layout.
#[derive(Debug, Clone, PartialEq)]
pub struct CardsLayout {
    /// `cardSize`, 50 to 800 step 10, default 200.
    pub card_size: f64,
    /// `image`: the property whose value is the card's image, written
    /// qualified (`note.cover`, `formula.art`). Absent by default.
    pub image: Option<String>,
    pub image_fit: ImageFit,
    /// `imageAspectRatio`, 0.25 to 2.5 step 0.05, default 1.
    pub image_aspect_ratio: f64,
}

impl Default for CardsLayout {
    fn default() -> CardsLayout {
        CardsLayout {
            card_size: CARD_SIZE_DEFAULT,
            image: None,
            image_fit: ImageFit::default(),
            image_aspect_ratio: CARDS_ASPECT_DEFAULT,
        }
    }
}

impl CardsLayout {
    pub fn of(view: &View) -> CardsLayout {
        CardsLayout {
            card_size: number_key(view, "cardSize").unwrap_or(CARD_SIZE_DEFAULT),
            image: image_key(view),
            image_fit: ImageFit::of(str_key(view, "imageFit")),
            image_aspect_ratio: number_key(view, "imageAspectRatio")
                .unwrap_or(CARDS_ASPECT_DEFAULT),
        }
    }
}

/// The `list` layout.
#[derive(Debug, Clone, PartialEq)]
pub struct ListLayout {
    pub markers: Markers,
    /// `separator`: what joins a row's property values, default `", "`.
    pub separator: String,
    /// The "Indent properties" toggle, [`INDENT_PROPERTIES_KEY`].
    pub indent_properties: bool,
}

impl Default for ListLayout {
    fn default() -> ListLayout {
        ListLayout {
            markers: Markers::default(),
            separator: SEPARATOR_DEFAULT.to_string(),
            indent_properties: false,
        }
    }
}

impl ListLayout {
    pub fn of(view: &View) -> ListLayout {
        ListLayout {
            markers: Markers::of(str_key(view, "markers")),
            // A `separator: ""` is a separator: only an absent key — or one
            // whose value is not a string — falls back to the default.
            separator: str_key(view, "separator")
                .map(str::to_string)
                .unwrap_or_else(|| SEPARATOR_DEFAULT.to_string()),
            indent_properties: view
                .preserved
                .get(INDENT_PROPERTIES_KEY)
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }
}

/// The `kanban` layout: one column per `groupBy` value.
#[derive(Debug, Clone, PartialEq)]
pub struct KanbanLayout {
    /// `columnWidth`, 200 to 500 step 10, default 280.
    pub column_width: f64,
    pub image: Option<String>,
    pub image_fit: ImageFit,
    /// `imageAspectRatio`, 0.25 to 2.5 step 0.05, default **0.5** — the one
    /// key whose default differs from the cards layout's.
    pub image_aspect_ratio: f64,
}

impl Default for KanbanLayout {
    fn default() -> KanbanLayout {
        KanbanLayout {
            column_width: COLUMN_WIDTH_DEFAULT,
            image: None,
            image_fit: ImageFit::default(),
            image_aspect_ratio: KANBAN_ASPECT_DEFAULT,
        }
    }
}

impl KanbanLayout {
    pub fn of(view: &View) -> KanbanLayout {
        KanbanLayout {
            column_width: number_key(view, "columnWidth").unwrap_or(COLUMN_WIDTH_DEFAULT),
            image: image_key(view),
            image_fit: ImageFit::of(str_key(view, "imageFit")),
            image_aspect_ratio: number_key(view, "imageAspectRatio")
                .unwrap_or(KANBAN_ASPECT_DEFAULT),
        }
    }
}

// ---------------------------------------------------------------------------
// The sliders' own ranges
// ---------------------------------------------------------------------------

pub const CARD_SIZE_RANGE: (f64, f64, f64) = (50., 800., 10.);
pub const CARD_SIZE_DEFAULT: f64 = 200.;
pub const ASPECT_RANGE: (f64, f64, f64) = (0.25, 2.5, 0.05);
pub const CARDS_ASPECT_DEFAULT: f64 = 1.;
pub const KANBAN_ASPECT_DEFAULT: f64 = 0.5;
pub const COLUMN_WIDTH_RANGE: (f64, f64, f64) = (200., 500., 10.);
pub const COLUMN_WIDTH_DEFAULT: f64 = 280.;
pub const SEPARATOR_DEFAULT: &str = ", ";

/// Snaps `v` to a slider's `(min, max, step)`, which is what the control
/// writes: `cardSize: 630` and `imageAspectRatio: 2` are both on their step.
pub fn snap(v: f64, (min, max, step): (f64, f64, f64)) -> f64 {
    let clamped = v.clamp(min, max);
    let steps = ((clamped - min) / step).round();
    let snapped = min + steps * step;
    // 0.25 + 35 * 0.05 is 2.0000000000000004 in binary floating point, and
    // the key is written from this number, so the step's own precision is
    // what comes back.
    let places = if step.fract() == 0. { 0 } else { 2 };
    let scale = 10f64.powi(places);
    (snapped * scale).round() / scale
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Changes a view's layout, which rewrites `type` and **keeps every key the
/// old layout wrote** — observed: a list view with `markers: number` and
/// `separator: "; "` became `type: kanban` with both keys still there.
pub fn set_kind(view: &mut View, kind: &str) {
    view.kind = kind.to_string();
}

/// `rowHeight`. Short is the default and its key is absent, so picking Short
/// removes the key rather than writing `rowHeight: ""`. **Unprobed**: the run
/// never drove the dropdown back to Short.
pub fn set_row_height(view: &mut View, h: RowHeight) {
    match h {
        RowHeight::Short => drop_key(view, "rowHeight"),
        other => set_str(view, "rowHeight", other.key()),
    }
}

/// `columnSize.<id>`, as a header drag writes it: an integer number of px
/// under the **qualified** id — a drag on the column `order` names `status`
/// wrote `note.status: 239`, and updated the fixture's `note.status: 150` in
/// place. The map keeps its own key order, and
/// a new id is appended.
pub fn set_column_size(view: &mut View, id: &str, width: f64) {
    let width = width.round().max(1.);
    let mut map = match view.preserved.get("columnSize").and_then(Value::as_mapping) {
        Some(m) => m.clone(),
        None => Mapping::new(),
    };
    map.insert(Value::from(qualify(id)), number(width));
    view.preserved
        .insert("columnSize".to_string(), Value::Mapping(map));
}

/// Drops one id from `columnSize`, and the key with it when it was the last
/// one — an empty mapping is not a shape the UI ever wrote.
pub fn clear_column_size(view: &mut View, id: &str) {
    let Some(map) = view.preserved.get("columnSize").and_then(Value::as_mapping) else {
        return;
    };
    let mut map = map.clone();
    map.remove(Value::from(qualify(id)));
    map.remove(Value::from(id.to_string()));
    map.remove(Value::from(written_id(id).to_string()));
    if map.is_empty() {
        drop_key(view, "columnSize");
    } else {
        view.preserved
            .insert("columnSize".to_string(), Value::Mapping(map));
    }
}

/// `cardSize`, snapped to the slider's 50-to-800 step 10.
pub fn set_card_size(view: &mut View, size: f64) {
    set_number(view, "cardSize", snap(size, CARD_SIZE_RANGE));
}

/// `columnWidth`, snapped to the slider's 200-to-500 step 10.
pub fn set_column_width(view: &mut View, width: f64) {
    set_number(view, "columnWidth", snap(width, COLUMN_WIDTH_RANGE));
}

/// `imageAspectRatio`, snapped to the slider's 0.25-to-2.5 step 0.05. An
/// integral ratio is written bare (`imageAspectRatio: 2` for 2.00).
pub fn set_image_aspect_ratio(view: &mut View, ratio: f64) {
    set_number(view, "imageAspectRatio", snap(ratio, ASPECT_RANGE));
}

/// `image`: the property picker writes a **qualified** id, so a bare one is
/// qualified here the way the picker's own rows are. `None` drops the key,
/// which is its default state.
pub fn set_image(view: &mut View, property: Option<&str>) {
    match property {
        None => drop_key(view, "image"),
        Some(id) => set_str(view, "image", &qualify(id)),
    }
}

/// `imageFit`. Cover is the default and its key is absent.
pub fn set_image_fit(view: &mut View, fit: ImageFit) {
    match fit {
        ImageFit::Cover => drop_key(view, "imageFit"),
        ImageFit::Contain => set_str(view, "imageFit", fit.key()),
    }
}

/// `chartType`. Bar is the default and its key is absent.
pub fn set_chart_type(view: &mut View, kind: ChartType) {
    match kind {
        ChartType::Bar => drop_key(view, "chartType"),
        other => set_str(view, "chartType", other.key()),
    }
}

/// `x`: the category property, written qualified like the image picker.
/// `None` drops the key, which lets the view fall back to `groupBy` or its
/// first column.
pub fn set_chart_x(view: &mut View, property: Option<&str>) {
    match property {
        None => drop_key(view, "x"),
        Some(id) => set_str(view, "x", &qualify(id)),
    }
}

/// `y`: the numeric property, written qualified like the image picker.
/// `None` drops the key, which lets the view pick its first numeric column or
/// count rows.
pub fn set_chart_y(view: &mut View, property: Option<&str>) {
    match property {
        None => drop_key(view, "y"),
        Some(id) => set_str(view, "y", &qualify(id)),
    }
}

/// `aggregate`. Sum is the default and its key is absent.
pub fn set_chart_aggregate(view: &mut View, aggregate: ChartAggregate) {
    match aggregate {
        ChartAggregate::Sum => drop_key(view, "aggregate"),
        other => set_str(view, "aggregate", other.key()),
    }
}

/// `markers`. Every value is written, the default `bullet` included: unlike
/// the other dropdowns it has no empty value to fall back to.
pub fn set_markers(view: &mut View, markers: Markers) {
    set_str(view, "markers", markers.key());
}

/// `separator`, any string the text field holds.
pub fn set_separator(view: &mut View, separator: &str) {
    set_str(view, "separator", separator);
}

/// The on/off state of a toggle that writes either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Off,
    On,
}

impl Toggle {
    const fn is_on(self) -> bool {
        matches!(self, Toggle::On)
    }
}

/// "Indent properties": `indentProperties`, written either way. Observed:
/// turning the toggle off writes `false` rather than removing the key.
pub fn set_indent_properties(view: &mut View, state: Toggle) {
    view.preserved.insert(
        INDENT_PROPERTIES_KEY.to_string(),
        Value::Bool(state.is_on()),
    );
}

/// `limit`, which the results panel writes as a bare number; `None` drops it,
/// which is what *Show all* does.
pub fn set_limit(view: &mut View, limit: Option<u64>) {
    view.limit = limit;
}

// ---------------------------------------------------------------------------
// The base's own edits: views, display names, formulas, group order
// ---------------------------------------------------------------------------
//
// What the view switcher, the properties panel and the group panel write
// above the layout keys. Each is observed where its note says so, and the
// rest is the plain reading of the file the application writes.

/// Whether two property ids name the same property: `status` and
/// `note.status` do, case-insensitively, which is how the vault compares
/// every other name.
pub fn same_property(a: &str, b: &str) -> bool {
    qualified_id(a).eq_ignore_ascii_case(&qualified_id(b))
}

/// The view's `name`. A file whose view has an empty name is refused,
/// so an empty or blank one is ignored here rather than written. **Unprobed**:
/// what the rename field does with a blank entry.
pub fn rename_view(view: &mut View, name: &str) {
    if !name.trim().is_empty() {
        view.name = name.to_string();
    }
}

/// *Duplicate view*: a clone of the `ix`th view inserted right after it,
/// under the same name — duplicate names are allowed, and every
/// added view is called `View`. Answers the clone's index, or `None` for an
/// `ix` the base has no view at.
pub fn duplicate_view(base: &mut Base, ix: usize) -> Option<usize> {
    let copy = base.views.get(ix)?.clone();
    base.views.insert(ix + 1, copy);
    Some(ix + 1)
}

/// *Delete view*. Deleting the last view leaves a base with none, which
/// [`crate::bases::table::build`] shows as the default table view and the
/// writer writes back as one; **unprobed** whether the menu refuses the last.
pub fn delete_view(base: &mut Base, ix: usize) {
    if ix < base.views.len() {
        base.views.remove(ix);
    }
}

/// Makes the `ix`th view the one the base opens on, which is the first in
/// `views`: the view is moved to index 0 and the rest keep their order.
pub fn make_default_view(base: &mut Base, ix: usize) {
    if ix < base.views.len() && ix != 0 {
        let view = base.views.remove(ix);
        base.views.insert(0, view);
    }
}

/// `properties.<id>.displayName`, which the property page writes
/// (s04-properties-panel). The lookup key is the **qualified** id — see
/// [`crate::bases::table::column`] — but the fixture carried both `status:` and
/// `note.rating:` spellings, so an existing entry for the same property is
/// updated under whichever spelling it has, and a new one is inserted under
/// the qualified id. `None` or an empty name clears it, and a config left
/// with nothing in it is dropped.
pub fn set_display_name(base: &mut Base, id: &str, name: Option<&str>) {
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    let existing = base
        .properties
        .keys()
        .find(|k| same_property(k, id))
        .cloned();
    match (existing, name) {
        (Some(key), Some(name)) => {
            base.properties[&key].display_name = Some(name.to_string());
        }
        (Some(key), None) => {
            let cfg = &mut base.properties[&key];
            cfg.display_name = None;
            if cfg.is_dropped() {
                base.properties.shift_remove(&key);
            }
        }
        (None, Some(name)) => {
            base.properties.insert(
                qualified_id(id),
                PropertyConfig {
                    display_name: Some(name.to_string()),
                    ..PropertyConfig::default()
                },
            );
        }
        (None, None) => {}
    }
}

/// Shows one more column: appends `id` to the view's `order`.
///
/// `shown` is the columns the view resolves to now, which is what a view
/// with no `order` needs: it shows the columns its rows imply, so naming one
/// more has to name those too, or the view would collapse to the one column.
/// The implied ids are materialized first and `id` goes after them.
/// **Unprobed** on a view with no `order`; observed on one with: *Add
/// formula* appended `formula.Untitled` to the end of `order`.
pub fn add_column(view: &mut View, shown: &[String], id: &str) {
    let order = view.order.get_or_insert_with(|| shown.to_vec());
    if !order.iter().any(|o| same_property(o, id)) {
        order.push(id.to_string());
    }
}

/// The name *Add formula* gives a new formula: `Untitled`, then `Untitled 1`,
/// `Untitled 2`, … while the name is taken. Only `Untitled` itself is
/// observed (s16 `fileAfterAddFormula`); the numbering is **unprobed**.
pub fn next_formula_name(base: &Base) -> String {
    let taken = |name: &str| base.formulas.keys().any(|k| k.eq_ignore_ascii_case(name));
    if !taken("Untitled") {
        return "Untitled".to_string();
    }
    (1..)
        .map(|n| format!("Untitled {n}"))
        .find(|name| !taken(name))
        .unwrap_or_else(|| "Untitled".to_string())
}

/// *Add formula*, observed on s16: writes `formulas: { Untitled: "" }` and
/// appends `formula.Untitled` to the view's `order`. `shown` is what
/// [`add_column`] needs for a view with no `order`. Answers the name.
pub fn add_formula(base: &mut Base, view_ix: usize, shown: &[String]) -> String {
    let name = next_formula_name(base);
    base.formulas.insert(name.clone(), String::new());
    if let Some(view) = base.views.get_mut(view_ix) {
        add_column(view, shown, &format!("formula.{name}"));
    }
    name
}

/// The formula editor's write: `formulas.<name>`, the statement verbatim. A
/// name the base has no formula for is added.
pub fn set_formula(base: &mut Base, name: &str, statement: &str) {
    base.formulas
        .insert(name.to_string(), statement.to_string());
}

/// Removes a formula and every reference to its `formula.<name>` id: from
/// each view's `order`, `sort`, `groupBy` and `summaries`, and from the
/// base's `properties`. **Unprobed** — the delete row's write was never
/// read; this is what leaves no dangling column behind.
pub fn remove_formula(base: &mut Base, name: &str) {
    base.formulas.shift_remove(name);
    let id = format!("formula.{name}");
    for view in &mut base.views {
        if let Some(order) = view.order.as_mut() {
            order.retain(|o| !same_property(o, &id));
        }
        view.sort.retain(|s| !same_property(&s.property, &id));
        if view
            .group_by
            .as_ref()
            .is_some_and(|g| same_property(&g.property, &id))
        {
            view.group_by = None;
        }
        view.summaries.retain(|k, _| !same_property(k, &id));
    }
    base.properties.retain(|k, _| !same_property(k, &id));
}

/// `groupOrder`: the groups the view shows, in order, a `None` naming the
/// no-value group as a YAML `null`. `None` removes the key, which the model
/// holds as an empty list — so `Some(vec![])` removes it too, and no
/// group-hiding-all state is representable; **unprobed** whether an empty
/// one is ever written.
pub fn set_group_order(view: &mut View, keys: Option<Vec<Option<String>>>) {
    view.group_order = keys
        .unwrap_or_default()
        .into_iter()
        .map(|k| match k {
            Some(s) => Value::String(s),
            None => Value::Null,
        })
        .collect();
}

/// Whether the group panel's direction reads *Manual*: the state in which
/// `groupOrder` is present. The file keeps `direction: ASC` beside it
/// (observed, s26 `hideColumn`), so the direction field alone cannot say.
pub fn is_manual_group(view: &View) -> bool {
    !view.group_order.is_empty()
}

/// A number as the writer writes it: integral values bare (`cardSize: 630`,
/// `imageAspectRatio: 2` for 2.00), the rest with their decimals.
pub fn number(v: f64) -> Value {
    if v.fract() == 0. && v.abs() < 9_007_199_254_740_992. {
        Value::from(crate::bases::num::to_i64(v))
    } else {
        Value::from(v)
    }
}

/// The property id as the loader holds it in memory: a bare `status` is
/// `note.status`, and an id that already names a namespace is left alone.
///
/// This is the spelling the model carries and the one `columnSize` and
/// `image` are written with (`note.status: 239` after a header drag,
/// `note.aliases` from the image picker). It is **not** what `order`, `sort`,
/// `groupBy` and a view's `summaries` are written with: the writer strips
/// `note.` from those on the way out (`crate::bases::base::written_id`), so
/// a file that said `note.price` comes back saying `price`, and a bare
/// `status` stays `status`.
pub fn qualify(id: &str) -> String {
    const NAMESPACES: &[&str] = &["file.", "note.", "formula."];
    if NAMESPACES.iter().any(|n| id.starts_with(n)) {
        id.to_string()
    } else {
        format!("note.{id}")
    }
}

fn set_str(view: &mut View, key: &str, value: &str) {
    view.preserved
        .insert(key.to_string(), Value::from(value.to_string()));
}

fn set_number(view: &mut View, key: &str, value: f64) {
    view.preserved.insert(key.to_string(), number(value));
}

fn drop_key(view: &mut View, key: &str) {
    view.preserved.shift_remove(key);
}

fn str_key<'v>(view: &'v View, key: &str) -> Option<&'v str> {
    view.preserved.get(key).and_then(Value::as_str)
}

fn number_key(view: &View, key: &str) -> Option<f64> {
    view.preserved.get(key).and_then(Value::as_f64)
}

/// `image` is a property id, and an empty string is no image rather than a
/// property with no name.
fn image_key(view: &View) -> Option<String> {
    property_key(view, "image")
}

/// A property id a layout reads, with an empty string treated as absent.
fn property_key(view: &View, key: &str) -> Option<String> {
    str_key(view, key)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn number_map(view: &View, key: &str) -> IndexMap<String, f64> {
    let mut out = IndexMap::new();
    if let Some(map) = view.preserved.get(key).and_then(Value::as_mapping) {
        for (k, v) in map {
            if let (Some(k), Some(v)) = (k.as_str(), v.as_f64()) {
                out.insert(k.to_string(), v);
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::panic, reason = "Test assertions fail by panicking.")]
mod tests {
    use super::*;
    use crate::bases::base::Base;

    fn view_of(yaml: &str) -> View {
        Base::from_yaml(yaml).expect("parses").views.remove(0)
    }

    #[test]
    fn a_view_with_no_layout_keys_is_every_default() {
        let v = view_of("views:\n  - type: cards\n    name: V\n");
        let Layout::Cards(cards) = Layout::of(&v) else {
            panic!("cards");
        };
        assert_eq!(cards, CardsLayout::default());
        assert_eq!(cards.card_size, 200.);
        assert_eq!(cards.image_aspect_ratio, 1.);
        assert_eq!(cards.image, None);
        assert_eq!(cards.image_fit, ImageFit::Cover);
    }

    #[test]
    fn the_kanban_aspect_ratio_defaults_lower_than_the_cards_one() {
        let v = view_of("views:\n  - type: kanban\n    name: V\n");
        let Layout::Kanban(k) = Layout::of(&v) else {
            panic!("kanban");
        };
        assert_eq!(k.image_aspect_ratio, 0.5);
        assert_eq!(k.column_width, 280.);
    }

    #[test]
    fn the_keys_are_read_off_the_views_own_map() {
        let v = view_of(
            "views:\n  - type: list\n    name: V\n    markers: number\n    separator: \"; \"\n",
        );
        let Layout::List(l) = Layout::of(&v) else {
            panic!("list");
        };
        assert_eq!(l.markers, Markers::Number);
        assert_eq!(l.separator, "; ");
        assert!(!l.indent_properties);
    }

    #[test]
    fn an_unknown_type_is_kept_as_it_was_written() {
        let v = view_of("views:\n  - type: nonsense\n    name: V\n");
        assert_eq!(Layout::of(&v), Layout::Unknown("nonsense".to_string()));
        assert!(!Layout::of(&v).is_known());
    }

    #[test]
    fn a_layout_reads_none_of_another_layouts_keys() {
        // Observed: picking Kanban for a list view rewrote `type` and left
        // the list keys in place, so a kanban view may carry `markers`.
        let mut v = view_of(
            "views:\n  - type: list\n    name: V\n    markers: number\n    separator: \"; \"\n",
        );
        set_kind(&mut v, "kanban");
        assert_eq!(Layout::of(&v), Layout::Kanban(KanbanLayout::default()));
        assert_eq!(
            v.preserved.get("markers").and_then(Value::as_str),
            Some("number")
        );
    }

    #[test]
    fn a_column_size_is_a_px_map_keyed_by_the_id_the_file_uses() {
        let v = view_of(
            "views:\n  - type: table\n    name: V\n    columnSize:\n      file.name: 232\n",
        );
        let Layout::Table(t) = Layout::of(&v) else {
            panic!("table");
        };
        assert_eq!(t.width_of("file.name"), Some(232.));
        assert_eq!(t.width_of("status"), None);
        assert_eq!(t.row_height, RowHeight::Short);
    }

    #[test]
    fn a_row_height_step_is_the_key_obsidian_writes() {
        let v = view_of("views:\n  - type: table\n    name: V\n    rowHeight: tall\n");
        let Layout::Table(t) = Layout::of(&v) else {
            panic!("table");
        };
        assert_eq!(t.row_height, RowHeight::Tall);
        assert_eq!(t.row_height.mult(), 3.);
        assert_eq!(RowHeight::Short.key(), "");
    }

    #[test]
    fn a_slider_snaps_to_its_own_step() {
        assert_eq!(snap(634., CARD_SIZE_RANGE), 630.);
        assert_eq!(snap(4000., CARD_SIZE_RANGE), 800.);
        assert_eq!(snap(0., CARD_SIZE_RANGE), 50.);
        assert_eq!(snap(2.0, ASPECT_RANGE), 2.);
        assert_eq!(snap(1.02, ASPECT_RANGE), 1.);
        assert_eq!(snap(3., ASPECT_RANGE), 2.5);
        assert_eq!(snap(201., COLUMN_WIDTH_RANGE), 200.);
    }

    #[test]
    fn an_integral_number_is_written_bare() {
        let mut v = view_of("views:\n  - type: cards\n    name: V\n");
        set_card_size(&mut v, 630.);
        set_image_aspect_ratio(&mut v, 2.0);
        let base = Base {
            views: vec![v],
            ..Base::default()
        };
        let yaml = base.to_yaml();
        assert!(yaml.contains("cardSize: 630\n"), "{yaml}");
        assert!(yaml.contains("imageAspectRatio: 2\n"), "{yaml}");
    }

    #[test]
    fn a_fractional_ratio_keeps_its_decimals() {
        let mut v = view_of("views:\n  - type: kanban\n    name: V\n");
        set_image_aspect_ratio(&mut v, 0.75);
        assert_eq!(
            v.preserved.get("imageAspectRatio").and_then(Value::as_f64),
            Some(0.75)
        );
    }

    #[test]
    fn a_default_dropdown_value_drops_its_key() {
        let mut v = view_of(
            "views:\n  - type: table\n    name: V\n    rowHeight: tall\n    imageFit: contain\n",
        );
        set_row_height(&mut v, RowHeight::Short);
        set_image_fit(&mut v, ImageFit::Cover);
        assert!(!v.preserved.contains_key("rowHeight"));
        assert!(!v.preserved.contains_key("imageFit"));
    }

    #[test]
    fn markers_writes_every_value_including_its_default() {
        let mut v = view_of("views:\n  - type: list\n    name: V\n    markers: number\n");
        set_markers(&mut v, Markers::Bullet);
        assert_eq!(
            v.preserved.get("markers").and_then(Value::as_str),
            Some("bullet")
        );
    }

    #[test]
    fn indent_properties_is_written_both_ways_and_never_dropped() {
        let mut v = view_of("views:\n  - type: list\n    name: V\n");
        assert!(!ListLayout::of(&v).indent_properties);
        set_indent_properties(&mut v, Toggle::On);
        assert_eq!(
            v.preserved.get("indentProperties"),
            Some(&Value::Bool(true))
        );
        assert!(ListLayout::of(&v).indent_properties);
        // Observed: turning it off writes `false`; the key stays.
        set_indent_properties(&mut v, Toggle::Off);
        assert_eq!(
            v.preserved.get("indentProperties"),
            Some(&Value::Bool(false))
        );
        assert!(!ListLayout::of(&v).indent_properties);
    }

    #[test]
    fn the_image_picker_writes_a_qualified_id() {
        let mut v = view_of("views:\n  - type: cards\n    name: V\n");
        set_image(&mut v, Some("cover"));
        assert_eq!(
            v.preserved.get("image").and_then(Value::as_str),
            Some("note.cover")
        );
        set_image(&mut v, Some("formula.art"));
        assert_eq!(
            v.preserved.get("image").and_then(Value::as_str),
            Some("formula.art")
        );
        set_image(&mut v, None);
        assert!(!v.preserved.contains_key("image"));
    }

    #[test]
    fn a_layout_key_is_written_after_every_other_key() {
        // `preserved` is written last and in file order, so a key the UI
        // writes lands after a plugin's unknown key.
        let mut v = view_of(
            "views:\n  - type: table\n    name: V\n    pluginKey: x\n    order:\n      - file.name\n",
        );
        set_row_height(&mut v, RowHeight::Medium);
        let keys = v.key_order();
        assert_eq!(
            keys,
            vec!["type", "name", "order", "pluginKey", "rowHeight"]
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_column_size_drops_its_key_with_its_last_entry() {
        let mut v = view_of(
            "views:\n  - type: table\n    name: V\n    columnSize:\n      file.name: 232\n      status: 90\n",
        );
        clear_column_size(&mut v, "file.name");
        assert!(v.preserved.contains_key("columnSize"));
        clear_column_size(&mut v, "status");
        assert!(!v.preserved.contains_key("columnSize"));
    }

    #[test]
    fn a_hand_written_value_is_never_clamped_on_the_way_in() {
        let v = view_of("views:\n  - type: cards\n    name: V\n    cardSize: 4000\n");
        let Layout::Cards(c) = Layout::of(&v) else {
            panic!("cards");
        };
        assert_eq!(c.card_size, 4000.);
    }

    #[test]
    fn the_four_registered_layouts_have_obsidians_labels_and_icons() {
        assert_eq!(kind_label("kanban"), Some("Kanban"));
        assert_eq!(kind_icon("kanban"), Some("kanban-square"));
        assert_eq!(kind_icon("cards"), Some("layout-grid"));
        assert_eq!(kind_label("chart"), Some("Chart"));
        assert_eq!(kind_icon("chart"), Some("chart-column"));
        assert_eq!(kind_label("map"), None);
        assert_eq!(LAYOUTS.len(), 5);
    }

    #[test]
    fn a_chart_with_no_keys_is_a_bar_chart_counting_by_its_first_column() {
        let v = view_of("views:\n  - type: chart\n    name: V\n");
        let Layout::Chart(chart) = Layout::of(&v) else {
            panic!("chart");
        };
        assert_eq!(chart, ChartLayout::default());
        assert_eq!(chart.chart_type, ChartType::Bar);
        assert_eq!(chart.x, None);
        assert_eq!(chart.y, None);
        assert_eq!(chart.aggregate, ChartAggregate::Sum);
    }

    #[test]
    fn the_chart_keys_are_read_off_the_views_own_map() {
        let v = view_of(
            "views:\n  - type: chart\n    name: V\n    chartType: line\n    x: status\n    y: rating\n    aggregate: mean\n",
        );
        let Layout::Chart(chart) = Layout::of(&v) else {
            panic!("chart");
        };
        assert_eq!(chart.chart_type, ChartType::Line);
        assert_eq!(chart.x.as_deref(), Some("status"));
        assert_eq!(chart.y.as_deref(), Some("rating"));
        assert_eq!(chart.aggregate, ChartAggregate::Mean);
    }

    #[test]
    fn chart_setters_write_defaults_away_and_qualify_property_ids() {
        let mut v = view_of("views:\n  - type: chart\n    name: V\n");
        set_chart_type(&mut v, ChartType::Pie);
        assert_eq!(
            v.preserved.get("chartType").and_then(Value::as_str),
            Some("pie")
        );
        set_chart_x(&mut v, Some("status"));
        set_chart_y(&mut v, Some("formula.total"));
        assert_eq!(
            v.preserved.get("x").and_then(Value::as_str),
            Some("note.status")
        );
        assert_eq!(
            v.preserved.get("y").and_then(Value::as_str),
            Some("formula.total")
        );
        set_chart_aggregate(&mut v, ChartAggregate::Max);
        assert_eq!(
            v.preserved.get("aggregate").and_then(Value::as_str),
            Some("max")
        );
        set_chart_type(&mut v, ChartType::Bar);
        set_chart_aggregate(&mut v, ChartAggregate::Sum);
        set_chart_x(&mut v, None);
        set_chart_y(&mut v, None);
        for key in ["chartType", "aggregate", "x", "y"] {
            assert!(!v.preserved.contains_key(key), "{key}");
        }
    }

    #[test]
    fn chart_aggregate_aliases_are_read_as_mean() {
        for alias in ["mean", "avg", "average"] {
            let v = view_of(&format!(
                "views:\n  - type: chart\n    name: V\n    aggregate: {alias}\n"
            ));
            assert_eq!(
                ChartLayout::of(&v).aggregate,
                ChartAggregate::Mean,
                "{alias}"
            );
        }
    }

    /// `order` says `status`, `columnSize` says `note.status`, and a drag on
    /// that column writes the qualified key (1.14.5, 2026-10-30).
    #[test]
    fn a_column_width_is_found_under_either_spelling_and_written_qualified() {
        let text = "views:\n  - type: table\n    name: T\n    order:\n      - file.name\n      - status\n    columnSize:\n      file.name: 120\n      note.status: 150\n      price: 90\n";
        let mut base = Base::from_yaml(text).unwrap();
        let layout = TableLayout::of(&base.views[0]);
        assert_eq!(layout.width_of("status"), Some(150.));
        assert_eq!(layout.width_of("note.status"), Some(150.));
        assert_eq!(layout.width_of("price"), Some(90.));
        assert_eq!(layout.width_of("note.price"), Some(90.));
        assert_eq!(layout.width_of("file.name"), Some(120.));
        assert_eq!(layout.width_of("density"), None);

        set_column_size(&mut base.views[0], "status", 239.);
        let layout = TableLayout::of(&base.views[0]);
        assert_eq!(layout.column_size.get("note.status"), Some(&239.));
        assert_eq!(layout.column_size.len(), 3, "updated in place, not added");
        assert!(base.to_yaml().contains(
            "columnSize:\n      file.name: 120\n      note.status: 239\n      price: 90\n"
        ));

        clear_column_size(&mut base.views[0], "price");
        clear_column_size(&mut base.views[0], "status");
        assert_eq!(TableLayout::of(&base.views[0]).column_size.len(), 1);
    }

    // -----------------------------------------------------------------------
    // The base's own edits
    // -----------------------------------------------------------------------

    const TWO_VIEWS: &str = "views:\n  - type: table\n    name: First\n    order:\n      - file.name\n  - type: cards\n    name: Second\n    cardSize: 220\n";

    #[test]
    fn rename_view_writes_the_name_and_ignores_a_blank_one() {
        let mut base = Base::from_yaml(TWO_VIEWS).unwrap();
        rename_view(&mut base.views[1], "Gallery");
        assert!(
            base.to_yaml()
                .contains("  - type: cards\n    name: Gallery\n    cardSize: 220\n")
        );
        rename_view(&mut base.views[1], "  ");
        assert_eq!(base.views[1].name, "Gallery");
    }

    #[test]
    fn duplicate_view_inserts_a_same_named_clone_right_after() {
        let mut base = Base::from_yaml(TWO_VIEWS).unwrap();
        assert_eq!(duplicate_view(&mut base, 0), Some(1));
        assert_eq!(duplicate_view(&mut base, 9), None);
        assert_eq!(
            base.to_yaml(),
            "views:\n  - type: table\n    name: First\n    order:\n      - file.name\n  - type: table\n    name: First\n    order:\n      - file.name\n  - type: cards\n    name: Second\n    cardSize: 220\n"
        );
    }

    #[test]
    fn delete_view_removes_one_and_tolerates_a_stale_index() {
        let mut base = Base::from_yaml(TWO_VIEWS).unwrap();
        delete_view(&mut base, 0);
        assert_eq!(
            base.to_yaml(),
            "views:\n  - type: cards\n    name: Second\n    cardSize: 220\n"
        );
        delete_view(&mut base, 5);
        assert_eq!(base.views.len(), 1);
        delete_view(&mut base, 0);
        assert!(base.views.is_empty());
    }

    #[test]
    fn make_default_view_moves_it_first_and_keeps_the_rest_in_order() {
        let mut base = Base::from_yaml(
            "views:\n  - type: table\n    name: A\n  - type: table\n    name: B\n  - type: table\n    name: C\n",
        )
        .unwrap();
        make_default_view(&mut base, 2);
        assert_eq!(
            base.to_yaml(),
            "views:\n  - type: table\n    name: C\n  - type: table\n    name: A\n  - type: table\n    name: B\n"
        );
        make_default_view(&mut base, 0);
        make_default_view(&mut base, 7);
        assert_eq!(base.views[0].name, "C");
    }

    #[test]
    fn set_display_name_updates_either_spelling_and_inserts_qualified() {
        // The fixture's own two spellings (s04): `status:` and `note.rating:`.
        let mut base = Base::from_yaml(
            "properties:\n  status:\n    displayName: Status\n  note.rating:\n    displayName: Rating\nviews:\n  - type: table\n    name: V\n",
        )
        .unwrap();
        set_display_name(&mut base, "note.status", Some("State"));
        set_display_name(&mut base, "rating", Some("Stars"));
        set_display_name(&mut base, "due", Some("Due date"));
        set_display_name(&mut base, "formula.ppu", Some("Price per unit"));
        assert_eq!(
            base.to_yaml(),
            "properties:\n  status:\n    displayName: State\n  note.rating:\n    displayName: Stars\n  note.due:\n    displayName: Due date\n  formula.ppu:\n    displayName: Price per unit\nviews:\n  - type: table\n    name: V\n"
        );
    }

    #[test]
    fn clearing_a_display_name_drops_an_empty_config_and_keeps_a_full_one() {
        let mut base = Base::from_yaml(
            "properties:\n  status:\n    unknownPropKey: 1\n    displayName: Status\n  note.rating:\n    displayName: Rating\nviews:\n  - type: table\n    name: V\n",
        )
        .unwrap();
        set_display_name(&mut base, "rating", None);
        set_display_name(&mut base, "status", Some(""));
        set_display_name(&mut base, "nothing", None);
        assert_eq!(
            base.to_yaml(),
            "properties:\n  status:\n    unknownPropKey: 1\nviews:\n  - type: table\n    name: V\n"
        );
        set_display_name(&mut base, "status", None);
        assert!(
            base.properties.contains_key("status"),
            "the unknown key keeps it"
        );
        // The last named config gone, the whole key goes.
        let mut only = Base::from_yaml(
            "properties:\n  note.rating:\n    displayName: Rating\nviews:\n  - type: table\n    name: V\n",
        )
        .unwrap();
        set_display_name(&mut only, "rating", None);
        assert_eq!(only.to_yaml(), "views:\n  - type: table\n    name: V\n");
    }

    #[test]
    fn add_formula_writes_an_empty_untitled_and_appends_its_column() {
        // s16 `fileAfterAddFormula`: `Untitled: ""` under `formulas`, and
        // `formula.Untitled` at the end of the view's `order`.
        let mut base = Base::from_yaml(
            "formulas:\n  score: rating * 2\nviews:\n  - type: table\n    name: Table\n    order:\n      - file.name\n      - status\n",
        )
        .unwrap();
        assert_eq!(add_formula(&mut base, 0, &[]), "Untitled");
        assert_eq!(
            base.to_yaml(),
            "formulas:\n  score: rating * 2\n  Untitled: \"\"\nviews:\n  - type: table\n    name: Table\n    order:\n      - file.name\n      - status\n      - formula.Untitled\n"
        );
        assert_eq!(add_formula(&mut base, 0, &[]), "Untitled 1");
        assert_eq!(add_formula(&mut base, 0, &[]), "Untitled 2");
        assert_eq!(
            base.formulas.keys().collect::<Vec<_>>(),
            ["score", "Untitled", "Untitled 1", "Untitled 2"]
        );
        assert_eq!(
            base.views[0].order.as_deref().unwrap().last().unwrap(),
            "formula.Untitled 2"
        );
    }

    #[test]
    fn add_formula_materializes_the_implied_columns_of_a_view_with_no_order() {
        let mut base = Base::from_yaml("views:\n  - type: table\n    name: V\n").unwrap();
        let shown = vec!["note.status".to_string(), "note.density".to_string()];
        add_formula(&mut base, 0, &shown);
        assert_eq!(
            base.to_yaml(),
            "formulas:\n  Untitled: \"\"\nviews:\n  - type: table\n    name: V\n    order:\n      - status\n      - density\n      - formula.Untitled\n"
        );
        // ... and `order: []` is a list to append to, not an absent key.
        let mut hidden =
            Base::from_yaml("views:\n  - type: table\n    name: V\n    order: []\n").unwrap();
        add_formula(&mut hidden, 0, &shown);
        assert_eq!(
            hidden.views[0].order.as_deref().unwrap(),
            ["formula.Untitled"]
        );
        // A view index the base has no view at still adds the formula.
        let mut none = Base::from_yaml("views:\n  - type: table\n    name: V\n").unwrap();
        add_formula(&mut none, 3, &[]);
        assert!(none.formulas.contains_key("Untitled"));
        assert_eq!(none.views[0].order, None);
    }

    #[test]
    fn set_formula_writes_the_statement_verbatim() {
        let mut base =
            Base::from_yaml("formulas:\n  Untitled: \"\"\nviews:\n  - type: table\n    name: V\n")
                .unwrap();
        set_formula(&mut base, "Untitled", "rating * 2 + (d)");
        set_formula(&mut base, "label", "title + \" (\" + status + \")\"");
        assert_eq!(
            base.to_yaml(),
            "formulas:\n  Untitled: rating * 2 + (d)\n  label: title + \" (\" + status + \")\"\nviews:\n  - type: table\n    name: V\n"
        );
    }

    #[test]
    fn remove_formula_drops_it_and_every_reference_to_its_id() {
        let mut base = Base::from_yaml(
            "formulas:\n  score: rating * 2\n  label: title\nproperties:\n  formula.score:\n    displayName: Score\nviews:\n  - type: table\n    name: V\n    groupBy:\n      property: formula.score\n      direction: ASC\n    order:\n      - file.name\n      - formula.score\n      - formula.label\n    sort:\n      - property: formula.score\n        direction: DESC\n      - property: file.name\n    summaries:\n      formula.score: Max\n      rating: Average\n",
        )
        .unwrap();
        remove_formula(&mut base, "score");
        assert_eq!(
            base.to_yaml(),
            "formulas:\n  label: title\nviews:\n  - type: table\n    name: V\n    order:\n      - file.name\n      - formula.label\n    sort:\n      - property: file.name\n    summaries:\n      rating: Average\n"
        );
        remove_formula(&mut base, "nothing");
        assert_eq!(base.formulas.len(), 1);
    }

    #[test]
    fn set_group_order_writes_a_null_for_the_no_value_group_and_none_drops_it() {
        let mut base = Base::from_yaml(
            "views:\n  - type: kanban\n    name: Board\n    groupBy:\n      property: status\n      direction: ASC\n    order:\n      - file.name\n",
        )
        .unwrap();
        assert!(!is_manual_group(&base.views[0]));
        set_group_order(
            &mut base.views[0],
            Some(vec![
                Some("todo".to_string()),
                None,
                Some("doing".to_string()),
            ]),
        );
        assert!(is_manual_group(&base.views[0]));
        // s26 `hideColumn`: `groupOrder` between `groupBy` and `order`, and
        // the direction stays `ASC`.
        assert_eq!(
            base.to_yaml(),
            "views:\n  - type: kanban\n    name: Board\n    groupBy:\n      property: status\n      direction: ASC\n    groupOrder:\n      - todo\n      - null\n      - doing\n    order:\n      - file.name\n"
        );
        set_group_order(&mut base.views[0], None);
        assert!(!is_manual_group(&base.views[0]));
        assert!(!base.to_yaml().contains("groupOrder"));
    }
}
