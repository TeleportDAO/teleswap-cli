//! Table rendering with comfy-table, branded in TeleSwap colors when
//! stdout is an interactive terminal (plain otherwise, so piped/agent
//! output and test snapshots never carry ANSI codes).

use comfy_table::presets::UTF8_FULL_CONDENSED;
use comfy_table::{Attribute, Cell, Color, ContentArrangement, Table};

use super::CommandOutput;
use crate::brand;

fn brand_green() -> Color {
    Color::Rgb {
        r: brand::GREEN.0,
        g: brand::GREEN.1,
        b: brand::GREEN.2,
    }
}

pub(crate) fn render(output: &CommandOutput) {
    if output.rows.is_empty() {
        println!("No results.");
        return;
    }
    let colored = brand::stdout_colors_enabled();
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic);
    if colored {
        table.set_header(
            output
                .headers
                .iter()
                .map(|h| {
                    Cell::new(h)
                        .fg(brand_green())
                        .add_attribute(Attribute::Bold)
                })
                .collect::<Vec<_>>(),
        );
    } else {
        table.set_header(output.headers.clone());
    }
    for row in &output.rows {
        table.add_row(row.clone());
    }
    println!("{table}");
    for line in &output.footer {
        println!("{line}");
    }
}
