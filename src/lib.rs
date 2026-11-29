//! Kerf-aware one-dimensional cutting-stock planning.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt::Write as _;

/// A complete cutting job.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    /// Display unit, such as `mm` or `in`.
    pub units: String,
    /// Width consumed by every crosscut.
    pub kerf: f64,
    /// Material reserved at both ends of every opened stock piece.
    #[serde(default)]
    pub end_trim: f64,
    /// Offcuts at least this long are marked reusable.
    #[serde(default)]
    pub min_reusable: f64,
    /// Available stock inventory.
    pub stock: Vec<StockSpec>,
    /// Required finished parts.
    pub parts: Vec<PartSpec>,
}

/// One stock size and its available quantity.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StockSpec {
    pub label: String,
    pub length: f64,
    pub quantity: usize,
}

/// One finished-part size and quantity.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartSpec {
    pub label: String,
    pub length: f64,
    pub quantity: usize,
}

/// Whether the result was proven optimal or produced by the bounded fallback.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Method {
    Exact,
    BestFitDecreasing,
}

/// A finished plan.
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub units: String,
    pub method: Method,
    pub kerf: f64,
    pub end_trim: f64,
    pub min_reusable: f64,
    pub boards: Vec<BoardPlan>,
    pub total_stock: f64,
    pub total_parts: f64,
    pub total_kerf: f64,
    pub total_trim: f64,
    pub total_offcut: f64,
}

/// Cuts assigned to one stock piece.
#[derive(Clone, Debug, Serialize)]
pub struct BoardPlan {
    pub stock_label: String,
    pub stock_length: f64,
    pub pieces: Vec<PiecePlan>,
    pub offcut: f64,
    pub reusable: bool,
}

/// A single required part in a cutting sequence.
#[derive(Clone, Debug, Serialize)]
pub struct PiecePlan {
    pub label: String,
    pub length: f64,
}

/// Planning or validation failure.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid project: {0}")]
    Invalid(String),
    #[error("available stock cannot fit every requested part; first unplaced part is '{label}' ({length})")]
    InsufficientStock { label: String, length: f64 },
    #[error("could not parse TOML: {0}")]
    Toml(#[from] toml::de::Error),
}

#[derive(Clone, Debug)]
struct Piece {
    label: String,
    length: f64,
}

#[derive(Clone, Debug)]
struct OpenBoard {
    stock_index: usize,
    remaining: f64,
    pieces: Vec<Piece>,
}

#[derive(Clone, Debug)]
struct SearchBest {
    boards: Vec<OpenBoard>,
    total_stock: f64,
}

#[derive(Debug)]
struct Search<'a> {
    project: &'a Project,
    pieces: &'a [Piece],
    best: SearchBest,
}

impl Project {
    /// Parse and validate a TOML project.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Toml`] for malformed input and [`Error::Invalid`] when
    /// the decoded dimensions or inventory cannot form a valid project.
    pub fn from_toml(input: &str) -> Result<Self, Error> {
        let project: Self = toml::from_str(input)?;
        project.validate()?;
        Ok(project)
    }

    /// Validate dimensions, labels, and inventory.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`] with the first invalid field or invariant.
    pub fn validate(&self) -> Result<(), Error> {
        if self.units.trim().is_empty() {
            return Err(Error::Invalid("units must not be empty".into()));
        }
        validate_nonnegative("kerf", self.kerf)?;
        validate_nonnegative("end_trim", self.end_trim)?;
        validate_nonnegative("min_reusable", self.min_reusable)?;
        if self.stock.is_empty() {
            return Err(Error::Invalid(
                "at least one stock entry is required".into(),
            ));
        }
        if self.parts.is_empty() {
            return Err(Error::Invalid("at least one part entry is required".into()));
        }

        let mut stock_labels = HashSet::new();
        for stock in &self.stock {
            validate_label("stock", &stock.label)?;
            validate_positive("stock length", stock.length)?;
            if stock.quantity == 0 {
                return Err(Error::Invalid(format!(
                    "stock '{}' has zero quantity",
                    stock.label
                )));
            }
            if stock.length <= 2.0 * self.end_trim + self.kerf {
                return Err(Error::Invalid(format!(
                    "stock '{}' is not longer than its trims and one kerf",
                    stock.label
                )));
            }
            if !stock_labels.insert(stock.label.as_str()) {
                return Err(Error::Invalid(format!(
                    "duplicate stock label '{}'",
                    stock.label
                )));
            }
        }

        let mut part_labels = HashSet::new();
        for part in &self.parts {
            validate_label("part", &part.label)?;
            validate_positive("part length", part.length)?;
            if part.quantity == 0 {
                return Err(Error::Invalid(format!(
                    "part '{}' has zero quantity",
                    part.label
                )));
            }
            if !part_labels.insert(part.label.as_str()) {
                return Err(Error::Invalid(format!(
                    "duplicate part label '{}'",
                    part.label
                )));
            }
        }
        Ok(())
    }
}

/// Build a deterministic plan. Jobs at or below `exact_limit` parts use exhaustive
/// branch-and-bound search; larger jobs use best-fit decreasing.
///
/// # Errors
///
/// Returns [`Error::Invalid`] for an invalid project or
/// [`Error::InsufficientStock`] when the declared inventory cannot fit every part.
pub fn plan(project: &Project, exact_limit: usize) -> Result<Plan, Error> {
    project.validate()?;
    let pieces = expand_pieces(project);
    let (boards, method) = if pieces.len() <= exact_limit {
        let greedy = greedy_plan(project, &pieces)?;
        let mut search = Search {
            project,
            pieces: &pieces,
            best: SearchBest {
                total_stock: opened_stock_length(project, &greedy),
                boards: greedy,
            },
        };
        let mut counts: Vec<usize> = project.stock.iter().map(|s| s.quantity).collect();
        search.visit(0, &mut Vec::new(), &mut counts, 0.0);
        (search.best.boards, Method::Exact)
    } else {
        (greedy_plan(project, &pieces)?, Method::BestFitDecreasing)
    };
    Ok(finish_plan(project, boards, method))
}

impl Search<'_> {
    fn visit(
        &mut self,
        piece_index: usize,
        boards: &mut Vec<OpenBoard>,
        remaining_stock: &mut [usize],
        total_stock: f64,
    ) {
        if total_stock > self.best.total_stock + f64::EPSILON {
            return;
        }
        if piece_index == self.pieces.len() {
            let improves = total_stock < self.best.total_stock - f64::EPSILON
                || ((total_stock - self.best.total_stock).abs() <= f64::EPSILON
                    && canonical_key(self.project, boards)
                        < canonical_key(self.project, &self.best.boards));
            if improves {
                self.best = SearchBest {
                    boards: boards.clone(),
                    total_stock,
                };
            }
            return;
        }

        let piece = &self.pieces[piece_index];
        let required = piece.length + self.project.kerf;
        let mut tried_remaining: Vec<f64> = Vec::new();
        for board_index in 0..boards.len() {
            let available = boards[board_index].remaining;
            if available + f64::EPSILON < required
                || tried_remaining
                    .iter()
                    .any(|seen| (seen - available).abs() <= f64::EPSILON)
            {
                continue;
            }
            tried_remaining.push(available);
            boards[board_index].remaining -= required;
            boards[board_index].pieces.push(piece.clone());
            self.visit(piece_index + 1, boards, remaining_stock, total_stock);
            boards[board_index].pieces.pop();
            boards[board_index].remaining += required;
        }

        for stock_index in 0..self.project.stock.len() {
            let stock = &self.project.stock[stock_index];
            if remaining_stock[stock_index] == 0
                || usable_length(self.project, stock) + f64::EPSILON < required
            {
                continue;
            }
            let next_total = total_stock + stock.length;
            if next_total > self.best.total_stock + f64::EPSILON {
                continue;
            }
            remaining_stock[stock_index] -= 1;
            boards.push(OpenBoard {
                stock_index,
                remaining: usable_length(self.project, stock) - required,
                pieces: vec![piece.clone()],
            });
            self.visit(piece_index + 1, boards, remaining_stock, next_total);
            boards.pop();
            remaining_stock[stock_index] += 1;
        }
    }
}

fn expand_pieces(project: &Project) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = project
        .parts
        .iter()
        .flat_map(|part| {
            (0..part.quantity).map(|_| Piece {
                label: part.label.clone(),
                length: part.length,
            })
        })
        .collect();
    pieces.sort_by(|a, b| {
        b.length
            .total_cmp(&a.length)
            .then_with(|| a.label.cmp(&b.label))
    });
    pieces
}

fn greedy_plan(project: &Project, pieces: &[Piece]) -> Result<Vec<OpenBoard>, Error> {
    let mut remaining_stock: Vec<usize> = project.stock.iter().map(|s| s.quantity).collect();
    let mut boards: Vec<OpenBoard> = Vec::new();
    for piece in pieces {
        let required = piece.length + project.kerf;
        let existing = boards
            .iter()
            .enumerate()
            .filter(|(_, board)| board.remaining + f64::EPSILON >= required)
            .min_by(|(_, a), (_, b)| {
                (a.remaining - required)
                    .total_cmp(&(b.remaining - required))
                    .then_with(|| a.stock_index.cmp(&b.stock_index))
            })
            .map(|(index, _)| index);
        if let Some(index) = existing {
            boards[index].remaining -= required;
            boards[index].pieces.push(piece.clone());
            continue;
        }

        let stock_index = project
            .stock
            .iter()
            .enumerate()
            .filter(|(index, stock)| {
                remaining_stock[*index] > 0
                    && usable_length(project, stock) + f64::EPSILON >= required
            })
            .min_by(|(_, a), (_, b)| {
                a.length
                    .total_cmp(&b.length)
                    .then_with(|| a.label.cmp(&b.label))
            })
            .map(|(index, _)| index)
            .ok_or_else(|| Error::InsufficientStock {
                label: piece.label.clone(),
                length: piece.length,
            })?;
        remaining_stock[stock_index] -= 1;
        boards.push(OpenBoard {
            stock_index,
            remaining: usable_length(project, &project.stock[stock_index]) - required,
            pieces: vec![piece.clone()],
        });
    }
    Ok(boards)
}

fn finish_plan(project: &Project, mut boards: Vec<OpenBoard>, method: Method) -> Plan {
    boards.sort_by(|a, b| {
        project.stock[a.stock_index]
            .label
            .cmp(&project.stock[b.stock_index].label)
            .then_with(|| canonical_board_key(a).cmp(&canonical_board_key(b)))
    });
    let board_plans: Vec<BoardPlan> = boards
        .into_iter()
        .map(|board| {
            let stock = &project.stock[board.stock_index];
            BoardPlan {
                stock_label: stock.label.clone(),
                stock_length: stock.length,
                reusable: board.remaining + f64::EPSILON >= project.min_reusable,
                offcut: clean_zero(board.remaining),
                pieces: board
                    .pieces
                    .into_iter()
                    .map(|piece| PiecePlan {
                        label: piece.label,
                        length: piece.length,
                    })
                    .collect(),
            }
        })
        .collect();
    let total_stock = board_plans.iter().map(|b| b.stock_length).sum();
    let total_parts = board_plans
        .iter()
        .flat_map(|b| &b.pieces)
        .map(|p| p.length)
        .sum();
    let cut_count: usize = board_plans.iter().map(|b| b.pieces.len()).sum();
    let total_kerf = count_as_f64(cut_count) * project.kerf;
    let total_trim = count_as_f64(board_plans.len()) * 2.0 * project.end_trim;
    let total_offcut = board_plans.iter().map(|b| b.offcut).sum();
    Plan {
        units: project.units.clone(),
        method,
        kerf: project.kerf,
        end_trim: project.end_trim,
        min_reusable: project.min_reusable,
        boards: board_plans,
        total_stock,
        total_parts,
        total_kerf,
        total_trim,
        total_offcut,
    }
}

impl Plan {
    /// Render an auditable terminal report.
    #[must_use]
    pub fn render_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "kerfwise plan ({:?}) — {} board(s)",
            self.method,
            self.boards.len()
        );
        for (index, board) in self.boards.iter().enumerate() {
            let cuts = board
                .pieces
                .iter()
                .map(|piece| format!("{}:{}", piece.label, fmt_num(piece.length)))
                .collect::<Vec<_>>()
                .join(" | ");
            let reuse = if board.reusable { "reusable" } else { "scrap" };
            let _ = writeln!(
                out,
                "{:>2}. {} {} {} -> {} | offcut {} ({})",
                index + 1,
                board.stock_label,
                fmt_num(board.stock_length),
                self.units,
                cuts,
                fmt_num(board.offcut),
                reuse
            );
        }
        let _ = writeln!(
            out,
            "totals: stock {} {}, parts {}, kerf {}, trim {}, offcut {}",
            fmt_num(self.total_stock),
            self.units,
            fmt_num(self.total_parts),
            fmt_num(self.total_kerf),
            fmt_num(self.total_trim),
            fmt_num(self.total_offcut)
        );
        out
    }

    /// Render a standalone, dimensioned SVG cutting sheet.
    #[must_use]
    pub fn render_svg(&self) -> String {
        let width = 1200.0;
        let row_height = 92.0;
        let height = 110.0 + row_height * count_as_f64(self.boards.len()) + 70.0;
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width} {height}\" role=\"img\" aria-labelledby=\"title desc\">\n<title id=\"title\">Kerfwise cutting plan</title>\n<desc id=\"desc\">{} stock boards with assigned parts, kerfs, trims, and offcuts.</desc>\n<style>text{{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;fill:#18212b}}.title{{font:700 28px system-ui,sans-serif}}.sub{{fill:#536170}}.part{{fill:#8ecae6;stroke:#126782}}.alt{{fill:#bde0fe;stroke:#126782}}.kerf{{fill:#e76f51}}.trim{{fill:#6c757d}}.reuse{{fill:#90be6d;stroke:#527a3a}}.scrap{{fill:#e9c46a;stroke:#a46b12}}.label{{font-size:13px}}.small{{font-size:11px}}</style>\n<rect width=\"100%\" height=\"100%\" fill=\"#f8fafc\"/>\n<text x=\"40\" y=\"44\" class=\"title\">Kerfwise cutting plan</text>\n<text x=\"40\" y=\"70\" class=\"sub\">{} board(s) · kerf {} {} · end trim {} {} · {:?}</text>\n",
            self.boards.len(),
            self.boards.len(),
            fmt_num(self.kerf),
            escape_xml(&self.units),
            fmt_num(self.end_trim),
            escape_xml(&self.units),
            self.method
        );
        let chart_x = 210.0;
        let chart_width = 930.0;
        for (board_index, board) in self.boards.iter().enumerate() {
            let y = 105.0 + count_as_f64(board_index) * row_height;
            let scale = chart_width / board.stock_length;
            let _ = writeln!(
                svg,
                "<text x=\"40\" y=\"{}\" class=\"label\">#{:02} {} · {}</text>",
                y + 29.0,
                board_index + 1,
                escape_xml(&board.stock_label),
                fmt_num(board.stock_length)
            );
            let _ = writeln!(
                svg,
                "<rect x=\"{chart_x}\" y=\"{y}\" width=\"{chart_width}\" height=\"48\" fill=\"white\" stroke=\"#18212b\"/>"
            );
            let trim_width = self.end_trim * scale;
            if trim_width > 0.0 {
                let _ = writeln!(svg, "<rect class=\"trim\" x=\"{chart_x}\" y=\"{y}\" width=\"{trim_width}\" height=\"48\"/>");
            }
            let mut x = chart_x + trim_width;
            for (piece_index, piece) in board.pieces.iter().enumerate() {
                let piece_width = piece.length * scale;
                let class = if piece_index % 2 == 0 { "part" } else { "alt" };
                let _ = writeln!(svg, "<rect class=\"{class}\" x=\"{x}\" y=\"{y}\" width=\"{piece_width}\" height=\"48\"/>");
                if piece_width >= 55.0 {
                    let _ = writeln!(svg, "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" class=\"small\">{} {}</text>", x + piece_width / 2.0, y + 29.0, escape_xml(&piece.label), fmt_num(piece.length));
                }
                x += piece_width;
                let kerf_width = self.kerf * scale;
                let _ = writeln!(svg, "<rect class=\"kerf\" x=\"{x}\" y=\"{y}\" width=\"{kerf_width}\" height=\"48\"/>");
                x += kerf_width;
            }
            let offcut_width = board.offcut * scale;
            let offcut_class = if board.reusable { "reuse" } else { "scrap" };
            let _ = writeln!(svg, "<rect class=\"{offcut_class}\" x=\"{x}\" y=\"{y}\" width=\"{offcut_width}\" height=\"48\"/>");
            if offcut_width >= 90.0 {
                let _ = writeln!(svg, "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" class=\"small\">offcut {}</text>", x + offcut_width / 2.0, y + 29.0, fmt_num(board.offcut));
            }
            x += offcut_width;
            if trim_width > 0.0 {
                let _ = writeln!(svg, "<rect class=\"trim\" x=\"{x}\" y=\"{y}\" width=\"{trim_width}\" height=\"48\"/>");
            }
        }
        let legend_y = height - 35.0;
        let _ = writeln!(svg, "<text x=\"40\" y=\"{legend_y}\" class=\"small\">blue = part · red = kerf · gray = trim · green = reusable offcut · amber = scrap · all dimensions in {}</text>", escape_xml(&self.units));
        svg.push_str("</svg>\n");
        svg
    }
}

fn usable_length(project: &Project, stock: &StockSpec) -> f64 {
    stock.length - 2.0 * project.end_trim
}

fn opened_stock_length(project: &Project, boards: &[OpenBoard]) -> f64 {
    boards
        .iter()
        .map(|board| project.stock[board.stock_index].length)
        .sum()
}

fn canonical_key(project: &Project, boards: &[OpenBoard]) -> String {
    let mut keys: Vec<String> = boards
        .iter()
        .map(|board| {
            format!(
                "{}:{}",
                project.stock[board.stock_index].label,
                canonical_board_key(board)
            )
        })
        .collect();
    keys.sort();
    keys.join("|")
}

fn canonical_board_key(board: &OpenBoard) -> String {
    board
        .pieces
        .iter()
        .map(|piece| format!("{}:{:016x}", piece.label, piece.length.to_bits()))
        .collect::<Vec<_>>()
        .join(",")
}

fn validate_label(kind: &str, label: &str) -> Result<(), Error> {
    if label.trim().is_empty() {
        return Err(Error::Invalid(format!("{kind} label must not be empty")));
    }
    Ok(())
}

fn validate_nonnegative(name: &str, value: f64) -> Result<(), Error> {
    if !value.is_finite() || value < 0.0 {
        return Err(Error::Invalid(format!(
            "{name} must be a finite non-negative number"
        )));
    }
    Ok(())
}

fn validate_positive(name: &str, value: f64) -> Result<(), Error> {
    if !value.is_finite() || value <= 0.0 {
        return Err(Error::Invalid(format!(
            "{name} must be a finite positive number"
        )));
    }
    Ok(())
}

fn clean_zero(value: f64) -> f64 {
    if value.abs() < 1.0e-9 {
        0.0
    } else {
        value
    }
}

#[allow(clippy::cast_precision_loss)]
fn count_as_f64(value: usize) -> f64 {
    // Collection sizes would need to exceed 2^53 before this conversion loses
    // integer precision; such a plan cannot exist in memory on supported hosts.
    value as f64
}

fn fmt_num(value: f64) -> String {
    let formatted = format!("{value:.3}");
    formatted
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(parts: Vec<PartSpec>) -> Project {
        Project {
            units: "mm".into(),
            kerf: 3.0,
            end_trim: 5.0,
            min_reusable: 100.0,
            stock: vec![StockSpec {
                label: "2.4m".into(),
                length: 2400.0,
                quantity: 3,
            }],
            parts,
        }
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1.0e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn parses_strict_toml() {
        let input = r#"
units = "mm"
kerf = 3.2
end_trim = 5
min_reusable = 250
[[stock]]
label = "2.4m"
length = 2400
quantity = 2
[[parts]]
label = "rail"
length = 700
quantity = 3
"#;
        let parsed = Project::from_toml(input).expect("valid input");
        assert_eq!(parsed.parts[0].quantity, 3);
    }

    #[test]
    fn rejects_unknown_fields() {
        let input = r#"
units = "mm"
kerf = 3
mystery = true
[[stock]]
label = "board"
length = 1000
quantity = 1
[[parts]]
label = "part"
length = 100
quantity = 1
"#;
        assert!(Project::from_toml(input).is_err());
    }

    #[test]
    fn accounts_for_trim_and_every_crosscut() {
        let plan = plan(
            &project(vec![PartSpec {
                label: "rail".into(),
                length: 700.0,
                quantity: 3,
            }]),
            18,
        )
        .expect("plan");
        assert_eq!(plan.boards.len(), 1);
        assert_close(plan.total_kerf, 9.0);
        assert_close(plan.total_trim, 10.0);
        assert_close(plan.boards[0].offcut, 281.0);
    }

    #[test]
    fn reports_insufficient_inventory() {
        let mut job = project(vec![PartSpec {
            label: "long".into(),
            length: 2300.0,
            quantity: 4,
        }]);
        job.stock[0].quantity = 3;
        assert!(matches!(
            plan(&job, 18),
            Err(Error::InsufficientStock { .. })
        ));
    }

    #[test]
    fn exact_search_minimizes_opened_stock_length() {
        let job = Project {
            units: "mm".into(),
            kerf: 0.0,
            end_trim: 0.0,
            min_reusable: 50.0,
            stock: vec![
                StockSpec {
                    label: "short".into(),
                    length: 600.0,
                    quantity: 2,
                },
                StockSpec {
                    label: "long".into(),
                    length: 1300.0,
                    quantity: 1,
                },
            ],
            parts: vec![PartSpec {
                label: "panel".into(),
                length: 500.0,
                quantity: 2,
            }],
        };
        let result = plan(&job, 18).expect("plan");
        assert_close(result.total_stock, 1200.0);
        assert_eq!(result.boards.len(), 2);
        assert_eq!(result.method, Method::Exact);
    }

    #[test]
    fn large_job_uses_deterministic_fallback() {
        let result = plan(
            &project(vec![PartSpec {
                label: "slat".into(),
                length: 100.0,
                quantity: 20,
            }]),
            10,
        )
        .expect("plan");
        assert_eq!(result.method, Method::BestFitDecreasing);
    }

    #[test]
    fn reusable_threshold_is_inclusive() {
        let mut job = project(vec![PartSpec {
            label: "rail".into(),
            length: 2287.0,
            quantity: 1,
        }]);
        job.min_reusable = 100.0;
        let result = plan(&job, 18).expect("plan");
        assert_close(result.boards[0].offcut, 100.0);
        assert!(result.boards[0].reusable);
    }

    #[test]
    fn output_is_deterministic() {
        let job = project(vec![
            PartSpec {
                label: "a".into(),
                length: 500.0,
                quantity: 3,
            },
            PartSpec {
                label: "b".into(),
                length: 400.0,
                quantity: 2,
            },
        ]);
        let first = plan(&job, 18).expect("first").render_text();
        let second = plan(&job, 18).expect("second").render_text();
        assert_eq!(first, second);
    }

    #[test]
    fn svg_escapes_user_labels() {
        let mut job = project(vec![PartSpec {
            label: "A&B<1>".into(),
            length: 500.0,
            quantity: 1,
        }]);
        job.stock[0].label = "wood & more".into();
        let svg = plan(&job, 18).expect("plan").render_svg();
        assert!(svg.contains("A&amp;B&lt;1&gt;"));
        assert!(svg.contains("wood &amp; more"));
        assert!(!svg.contains("A&B<1>"));
    }

    #[test]
    fn text_report_contains_material_balance() {
        let result = plan(
            &project(vec![PartSpec {
                label: "rail".into(),
                length: 700.0,
                quantity: 2,
            }]),
            18,
        )
        .expect("plan");
        let text = result.render_text();
        assert!(text.contains("totals: stock"));
        let balance =
            result.total_parts + result.total_kerf + result.total_trim + result.total_offcut;
        assert!((balance - result.total_stock).abs() < 1.0e-9);
    }
}
