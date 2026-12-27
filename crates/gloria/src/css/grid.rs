//! The values of the grid properties (CSS Grid Layout Level 1, section 7 and section 8; `subgrid` of Level 2,
//! section 9) and their parsers.

use super::properties::{sourced, Sv};
use super::values::{parse_ident, parse_len_nonneg, Ctx, Len, LP, PR};
use cssparser::{Parser, Token};
use crate::count::{self, Deep, Kept};

/// Parses a length of a track size. The serialization finds the text of the length (`properties::sourced`).
fn parse_track_len(input: &mut Parser) -> PR<Len> {
    match sourced(input, |i| parse_len_nonneg(i, true).map(Sv::Len))? {
        Sv::Len(l) => Ok(l),
        _ => Err(()),
    }
}

/// The largest number of tracks that one `repeat()` or one track list can make.
pub const MAX_TRACKS: usize = 1000;

/// One side of a track sizing function. `L` is `Len` in a style sheet and `LP` in a computed style.
#[derive(Clone, Debug, PartialEq)]
pub enum Breadth<L> {
    Len(L),
    /// A flex factor (`fr`). It is valid only as a maximum.
    Fr(f32),
    MinContent,
    MaxContent,
    Auto,
    /// `fit-content(L)`. It is valid only as a maximum.
    FitContent(L),
}

/// A track sizing function: the minimum and the maximum. A size without `minmax()` gives the two sides:
/// a length gives the length two times, `1fr` gives `auto` and `1fr`, and `fit-content(L)` gives `auto` and the limit.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackSize<L> {
    pub min: Breadth<L>,
    pub max: Breadth<L>,
}

impl<L> TrackSize<L> {
    pub fn auto() -> TrackSize<L> {
        TrackSize { min: Breadth::Auto, max: Breadth::Auto }
    }
}

/// One entry of a track list.
#[derive(Clone, Debug, PartialEq)]
pub enum TrackEntry<L> {
    /// The names of the line at this place: `[a b]`.
    Names(Vec<String>),
    Track(TrackSize<L>),
    /// `repeat(auto-fill, ...)` or `repeat(auto-fit, ...)`. The entries are names and tracks.
    /// A `repeat()` with a number is expanded by the parser.
    Repeat { fit: bool, entries: Vec<TrackEntry<L>> },
    /// The first entry of the value `subgrid`. The entries after it are `Names` and at most one `NameRepeat`.
    Subgrid,
    /// `repeat(auto-fill, [a] [b] ...)` in the line names of a subgrid: the lists of names of one repetition.
    NameRepeat(Vec<Vec<String>>),
}

/// True if the value is `subgrid`.
pub fn is_subgrid<L>(list: &[TrackEntry<L>]) -> bool {
    matches!(list.first(), Some(TrackEntry::Subgrid))
}

/// The names that a subgrid gives to its lines: one list for each of the `lines` lines. The repetition with
/// `auto-fill` fills the lines that the other lists do not use. Names for lines that the subgrid does not have
/// are ignored (CSS Grid Layout Level 2, section 9.2).
pub fn subgrid_names<L>(list: &[TrackEntry<L>], lines: usize) -> Vec<Vec<String>> {
    let fixed = list.iter().filter(|e| matches!(e, TrackEntry::Names(_))).count();
    let mut out: Vec<Vec<String>> = Vec::new();
    for e in list {
        match e {
            TrackEntry::Names(n) => out.push(n.clone()),
            TrackEntry::NameRepeat(names) if !names.is_empty() => {
                for _ in 0..lines.saturating_sub(fixed) / names.len() {
                    out.extend(names.iter().cloned());
                }
            }
            _ => {}
        }
    }
    out.resize(lines, Vec::new());
    out
}

/// The span of a subgrid that has no span in its grid position: the number of its lists of line names minus
/// one, or the size of its areas (CSS Grid Layout Level 2, section 9.2). A repetition with `auto-fill` counts
/// one time.
pub fn subgrid_span<L>(list: &[TrackEntry<L>], area_tracks: usize) -> usize {
    let lists: usize = list
        .iter()
        .map(|e| match e {
            TrackEntry::Names(_) => 1,
            TrackEntry::NameRepeat(names) => names.len(),
            _ => 0,
        })
        .sum();
    lists.saturating_sub(1).max(area_tracks).clamp(1, MAX_TRACKS)
}

/// The value of `grid-template-columns` and of `grid-template-rows`. An empty list is `none`.
pub type TrackList<L> = Vec<TrackEntry<L>>;

/// A named area of `grid-template-areas`. The numbers are track indices; the end is exclusive.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub name: String,
    pub rows: (usize, usize),
    pub columns: (usize, usize),
}

/// The value of `grid-template-areas`. `none` has zero rows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct GridAreas {
    pub rows: usize,
    pub columns: usize,
    pub areas: Vec<Area>,
}

/// The value of `grid-row-start`, `grid-row-end`, `grid-column-start`, and `grid-column-end`.
#[derive(Clone, Debug, PartialEq)]
pub enum GridLine {
    Auto,
    /// A name alone: the edge of the area with this name, or the first line with this name.
    Ident(crate::style::Text),
    /// A line number (not zero), and a name: then the number counts only the lines with the name.
    Line(i32, Option<crate::style::Text>),
    Span(u32, Option<crate::style::Text>),
}

/// The value of `grid-auto-flow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridAutoFlow {
    pub column: bool,
    pub dense: bool,
}

fn compute_breadth(b: &Breadth<Len>, ctx: &Ctx) -> Breadth<LP> {
    match b {
        Breadth::Len(l) => Breadth::Len(l.to_lp(ctx)),
        Breadth::Fr(f) => Breadth::Fr(*f),
        Breadth::MinContent => Breadth::MinContent,
        Breadth::MaxContent => Breadth::MaxContent,
        Breadth::Auto => Breadth::Auto,
        Breadth::FitContent(l) => Breadth::FitContent(l.to_lp(ctx)),
    }
}

pub fn compute_track(t: &TrackSize<Len>, ctx: &Ctx) -> TrackSize<LP> {
    TrackSize { min: compute_breadth(&t.min, ctx), max: compute_breadth(&t.max, ctx) }
}

pub fn compute_list(list: &[TrackEntry<Len>], ctx: &Ctx) -> TrackList<LP> {
    list.iter()
        .map(|e| match e {
            TrackEntry::Names(n) => TrackEntry::Names(n.clone()),
            TrackEntry::Track(t) => TrackEntry::Track(compute_track(t, ctx)),
            TrackEntry::Repeat { fit, entries } => TrackEntry::Repeat { fit: *fit, entries: compute_list(entries, ctx) },
            TrackEntry::Subgrid => TrackEntry::Subgrid,
            TrackEntry::NameRepeat(n) => TrackEntry::NameRepeat(n.clone()),
        })
        .collect()
}

fn keyword(input: &mut Parser, word: &str) -> bool {
    input.try_parse(|i| i.expect_ident_matching(word)).is_ok()
}

/// Parses a breadth. `flex` permits a flex factor.
fn parse_breadth(input: &mut Parser, flex: bool) -> PR<Breadth<Len>> {
    if let Ok(l) = input.try_parse(parse_track_len) {
        return Ok(Breadth::Len(l));
    }
    let token = input.next().map_err(|_| ())?.clone();
    match token {
        Token::Dimension { value, ref unit, .. } if flex && unit.eq_ignore_ascii_case("fr") && value >= 0.0 => {
            Ok(Breadth::Fr(value))
        }
        Token::Ident(ref s) => match s.to_ascii_lowercase().as_str() {
            "min-content" => Ok(Breadth::MinContent),
            "max-content" => Ok(Breadth::MaxContent),
            "auto" => Ok(Breadth::Auto),
            _ => Err(()),
        },
        _ => Err(()),
    }
}

/// Parses one `<track-size>`.
pub fn parse_track_size(input: &mut Parser) -> PR<TrackSize<Len>> {
    if let Ok(b) = input.try_parse(|i| parse_breadth(i, true)) {
        return Ok(match b {
            Breadth::Fr(f) => TrackSize { min: Breadth::Auto, max: Breadth::Fr(f) },
            b => TrackSize { min: b.clone(), max: b },
        });
    }
    let name = input.expect_function().map_err(|_| ())?.to_ascii_lowercase();
    input
        .parse_nested_block(|i| {
            let r: PR<TrackSize<Len>> = (|| match name.as_str() {
                "minmax" => {
                    let min = parse_breadth(i, false)?;
                    i.expect_comma().map_err(|_| ())?;
                    let max = parse_breadth(i, true)?;
                    Ok(TrackSize { min, max })
                }
                "fit-content" => {
                    let limit = parse_track_len(i)?;
                    Ok(TrackSize { min: Breadth::Auto, max: Breadth::FitContent(limit) })
                }
                _ => Err(()),
            })();
            r.map_err(|_| i.new_custom_error::<(), ()>(()))
        })
        .map_err(|_| ())
}

/// Parses the names of a line: `[a b]`. `span` and `auto` are not names.
fn parse_line_names(input: &mut Parser) -> PR<Vec<String>> {
    input.expect_square_bracket_block().map_err(|_| ())?;
    input
        .parse_nested_block(|i| {
            let mut names = Vec::new();
            while let Ok(name) = i.try_parse(|i| i.expect_ident_cloned()) {
                if name.eq_ignore_ascii_case("span") || name.eq_ignore_ascii_case("auto") {
                    return Err(i.new_custom_error::<(), ()>(()));
                }
                names.push(name.to_string());
            }
            Ok(names)
        })
        .map_err(|_| ())
}

/// True if the track has a size that does not depend on content: an automatic repetition needs it.
fn is_fixed(t: &TrackSize<Len>) -> bool {
    matches!(t.max, Breadth::Len(_)) || matches!(t.min, Breadth::Len(_))
}

/// Parses the entries of a track list up to the end of the list. `in_repeat` is true in `repeat()`.
fn parse_entries(input: &mut Parser, in_repeat: bool) -> PR<TrackList<Len>> {
    let mut out: TrackList<Len> = Vec::new();
    let mut tracks = 0usize;
    let mut auto_repeat = false;
    loop {
        if let Ok(names) = input.try_parse(parse_line_names) {
            out.push(TrackEntry::Names(names));
            continue;
        }
        if let Ok(t) = input.try_parse(parse_track_size) {
            out.push(TrackEntry::Track(t));
            tracks += 1;
            continue;
        }
        if in_repeat {
            break;
        }
        let repeat = input.try_parse(|i| {
            i.expect_function_matching("repeat").map_err(|_| ())?;
            i.parse_nested_block(|i| {
                let r: PR<(Option<bool>, usize, TrackList<Len>)> = (|| {
                    let (auto, count) = if keyword(i, "auto-fill") {
                        (Some(false), 1)
                    } else if keyword(i, "auto-fit") {
                        (Some(true), 1)
                    } else {
                        let n = super::values::parse_integer(i, 1)?;
                        (None, n as usize)
                    };
                    i.expect_comma().map_err(|_| ())?;
                    let entries = parse_entries(i, true)?;
                    i.expect_exhausted().map_err(|_| ())?;
                    Ok((auto, count, entries))
                })();
                r.map_err(|_| i.new_custom_error::<(), ()>(()))
            })
            .map_err(|_| ())
        });
        let Ok((auto, count, entries)) = repeat else { break };
        let inner = entries.iter().filter(|e| matches!(e, TrackEntry::Track(_))).count();
        if inner == 0 {
            return Err(());
        }
        match auto {
            Some(fit) => {
                let fixed = entries.iter().all(|e| match e {
                    TrackEntry::Track(t) => is_fixed(t),
                    _ => true,
                });
                if auto_repeat || !fixed {
                    return Err(());
                }
                auto_repeat = true;
                tracks += inner;
                out.push(TrackEntry::Repeat { fit, entries });
            }
            None => {
                let count = count.min(MAX_TRACKS / inner).max(1);
                tracks += inner * count;
                // The names are strings of each entry, and the text has them one time.
                if !count::fits(entries.deep().saturating_mul(count)) {
                    return Err(());
                }
                for _ in 0..count {
                    out.extend(entries.iter().cloned());
                }
            }
        }
        if tracks > MAX_TRACKS {
            return Err(());
        }
    }
    if tracks == 0 {
        return Err(());
    }
    Ok(out)
}

/// Parses the line names of a subgrid, after the keyword: `[ <line-names> | repeat(<count> | auto-fill, <line-names>+) ]*`.
/// A repetition with a number is expanded.
fn parse_subgrid_names(input: &mut Parser) -> PR<TrackList<Len>> {
    let mut out: TrackList<Len> = vec![TrackEntry::Subgrid];
    let mut lists = 0usize;
    let mut auto = false;
    loop {
        if let Ok(names) = input.try_parse(parse_line_names) {
            out.push(TrackEntry::Names(names));
            lists += 1;
        } else if let Ok((count, names)) = input.try_parse(|i| {
            i.expect_function_matching("repeat").map_err(|_| ())?;
            i.parse_nested_block(|i| {
                let r: PR<(Option<usize>, Vec<Vec<String>>)> = (|| {
                    let count = if keyword(i, "auto-fill") {
                        None
                    } else {
                        let n = super::values::parse_integer(i, 1)?;
                        Some(n as usize)
                    };
                    i.expect_comma().map_err(|_| ())?;
                    let mut names = vec![parse_line_names(i)?];
                    while let Ok(n) = i.try_parse(parse_line_names) {
                        names.push(n);
                    }
                    i.expect_exhausted().map_err(|_| ())?;
                    Ok((count, names))
                })();
                r.map_err(|_| i.new_custom_error::<(), ()>(()))
            })
            .map_err(|_| ())
        }) {
            match count {
                None if auto => return Err(()),
                None => {
                    auto = true;
                    lists += names.len();
                    out.push(TrackEntry::NameRepeat(names));
                }
                Some(count) => {
                    let count = count.min(MAX_TRACKS / names.len()).max(1);
                    lists += count * names.len();
                    if !count::fits(names.deep().saturating_mul(count)) {
                        return Err(());
                    }
                    for _ in 0..count {
                        out.extend(names.iter().cloned().map(TrackEntry::Names));
                    }
                }
            }
        } else {
            break;
        }
        if lists > MAX_TRACKS + 1 {
            return Err(());
        }
    }
    Ok(out)
}

/// Parses the value of `grid-template-columns` or `grid-template-rows`.
pub fn parse_track_list(input: &mut Parser) -> PR<TrackList<Len>> {
    match sourced(input, |i| parse_track_list_value(i).map(|l| Sv::Tracks(Kept::new(l))))? {
        Sv::Tracks(list) => Ok(list.take()),
        _ => Err(()),
    }
}

fn parse_track_list_value(input: &mut Parser) -> PR<TrackList<Len>> {
    if keyword(input, "none") {
        return Ok(Vec::new());
    }
    if keyword(input, "subgrid") {
        return parse_subgrid_names(input);
    }
    parse_entries(input, false)
}

/// Parses the value of `grid-auto-columns` or `grid-auto-rows`: one or more track sizes.
pub fn parse_auto_tracks(input: &mut Parser) -> PR<Vec<TrackSize<Len>>> {
    let mut out = vec![parse_track_size(input)?];
    while let Ok(t) = input.try_parse(parse_track_size) {
        out.push(t);
    }
    Ok(out)
}

/// Makes the areas from the strings of `grid-template-areas`. Each string is one row.
pub fn areas_from_rows(rows: &[String]) -> PR<GridAreas> {
    let mut grid: Vec<Vec<String>> = Vec::new();
    for row in rows {
        let cells: Vec<String> = row
            .split_ascii_whitespace()
            .map(|c| if c.chars().all(|ch| ch == '.') { String::new() } else { c.to_string() })
            .collect();
        if cells.is_empty() || grid.first().is_some_and(|f| f.len() != cells.len()) {
            return Err(());
        }
        grid.push(cells);
    }
    let columns = grid.first().map_or(0, Vec::len);
    let mut areas: Vec<Area> = Vec::new();
    for (r, row) in grid.iter().enumerate() {
        for (c, name) in row.iter().enumerate() {
            if name.is_empty() {
                continue;
            }
            match areas.iter_mut().find(|a| a.name == *name) {
                Some(a) => {
                    a.rows = (a.rows.0.min(r), a.rows.1.max(r + 1));
                    a.columns = (a.columns.0.min(c), a.columns.1.max(c + 1));
                }
                None => areas.push(Area { name: name.clone(), rows: (r, r + 1), columns: (c, c + 1) }),
            }
        }
    }
    // Each area is a rectangle: all cells of its bounds have its name.
    for a in &areas {
        for row in &grid[a.rows.0..a.rows.1] {
            if row[a.columns.0..a.columns.1].iter().any(|n| *n != a.name) {
                return Err(());
            }
        }
    }
    Ok(GridAreas { rows: grid.len(), columns, areas })
}

/// Parses the value of `grid-template-areas`.
pub fn parse_areas(input: &mut Parser) -> PR<GridAreas> {
    if keyword(input, "none") {
        return Ok(GridAreas::default());
    }
    let mut rows = Vec::new();
    while let Ok(s) = input.try_parse(|i| i.expect_string_cloned()) {
        rows.push(s.to_string());
    }
    if rows.is_empty() {
        return Err(());
    }
    areas_from_rows(&rows)
}

/// Parses a `<grid-line>`.
pub fn parse_grid_line(input: &mut Parser) -> PR<GridLine> {
    let (mut span, mut number, mut name) = (false, None::<i32>, None::<String>);
    for _ in 0..3 {
        if number.is_none() {
            if let Ok(n) = input.try_parse(|i| super::values::parse_integer(i, i32::MIN)) {
                number = Some(n);
                continue;
            }
        }
        let Ok(word) = input.try_parse(|i| i.expect_ident_cloned().map(|s| s.to_string())) else { break };
        // The name of a line keeps its case. The keywords do not.
        match word.to_ascii_lowercase().as_str() {
            "auto" if !span && number.is_none() && name.is_none() => return Ok(GridLine::Auto),
            "span" if !span => span = true,
            "auto" | "span" => return Err(()),
            _ if name.is_none() => name = Some(word),
            _ => return Err(()),
        }
    }
    match (span, number, name) {
        (_, Some(0), _) => Err(()),
        (true, Some(n), _) if n < 0 => Err(()),
        (true, None, None) => Err(()),
        (true, n, name) => Ok(GridLine::Span(n.unwrap_or(1) as u32, name.map(Into::into))),
        (false, Some(n), name) => Ok(GridLine::Line(n, name.map(Into::into))),
        (false, None, Some(name)) => Ok(GridLine::Ident(name.into())),
        (false, None, None) => Err(()),
    }
}

/// Parses the value of `grid-auto-flow`.
pub fn parse_auto_flow(input: &mut Parser) -> PR<GridAutoFlow> {
    let mut flow = GridAutoFlow { column: false, dense: false };
    let mut any = false;
    let mut direction = false;
    while let Ok(word) = input.try_parse(parse_ident) {
        match word.as_str() {
            "row" | "column" if !direction => {
                direction = true;
                flow.column = word == "column";
            }
            "dense" if !flow.dense => flow.dense = true,
            _ => return Err(()),
        }
        any = true;
    }
    if any {
        Ok(flow)
    } else {
        Err(())
    }
}

/// The result of the `grid-template` shorthand: the rows, the columns, and the areas.
pub type Template = (TrackList<Len>, TrackList<Len>, GridAreas);

/// Parses the value of `grid-template`.
pub fn parse_template(input: &mut Parser) -> PR<Template> {
    let alone = input.try_parse(|i| if keyword(i, "none") { i.expect_exhausted().map_err(|_| ()) } else { Err(()) });
    if alone.is_ok() {
        return Ok((Vec::new(), Vec::new(), GridAreas::default()));
    }
    // The form `<rows> / <columns>`.
    let plain = input.try_parse(|i| {
        let rows = parse_track_list(i)?;
        i.expect_delim('/').map_err(|_| ())?;
        let columns = parse_track_list(i)?;
        Ok::<_, ()>((rows, columns))
    });
    if let Ok((rows, columns)) = plain {
        return Ok((rows, columns, GridAreas::default()));
    }
    // The form with one string for each row.
    let mut rows: TrackList<Len> = Vec::new();
    let mut strings = Vec::new();
    loop {
        if let Ok(names) = input.try_parse(parse_line_names) {
            rows.push(TrackEntry::Names(names));
        }
        let Ok(s) = input.try_parse(|i| i.expect_string_cloned()) else { break };
        strings.push(s.to_string());
        let size = input.try_parse(parse_track_size).unwrap_or(TrackSize::auto());
        rows.push(TrackEntry::Track(size));
        if let Ok(names) = input.try_parse(parse_line_names) {
            rows.push(TrackEntry::Names(names));
        }
    }
    if strings.is_empty() {
        return Err(());
    }
    let areas = areas_from_rows(&strings)?;
    let columns = if input.try_parse(|i| i.expect_delim('/')).is_ok() {
        let list = parse_entries(input, false)?;
        // Only an explicit track list is permitted here: no automatic repetition.
        if list.iter().any(|e| matches!(e, TrackEntry::Repeat { .. })) {
            return Err(());
        }
        list
    } else {
        Vec::new()
    };
    Ok((rows, columns, areas))
}
