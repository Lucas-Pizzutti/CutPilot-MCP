use crate::{list_annotated_tools, mcp_prompts_list, mcp_resources_list, SERVER_VERSION};
use std::fmt::Write;

pub(super) fn markdown() -> String {
    let mut output = format!(
        "# Kdenlive-MCP v{SERVER_VERSION} reference\n\n\
         Regenerate from the repository root with `cargo run --quiet --manifest-path server-rs/Cargo.toml -- --dump-catalog > docs/TOOLS.md`.\n\n\
         Descriptions and schemas come directly from the MCP server.\n"
    );
    for (label, list) in [
        ("Tools", list_annotated_tools()),
        ("Resources", mcp_resources_list()),
        ("Prompts", mcp_prompts_list()),
    ] {
        let entries = list.as_array().expect("MCP lists are arrays");
        writeln!(output, "\n## {label} ({})", entries.len()).unwrap();
        for item in entries {
            let name = item["name"].as_str().expect("MCP entry name");
            let description = item["description"].as_str().unwrap_or_default();
            writeln!(output, "\n### `{name}`\n\n{description}").unwrap();
            if let Some(uri) = item["uri"].as_str() {
                writeln!(
                    output,
                    "\n`{uri}` · `{}`",
                    item["mimeType"].as_str().unwrap_or_default()
                )
                .unwrap();
            }
            if let Some(args) = item["arguments"].as_array() {
                output.push('\n');
                for arg in args {
                    let required = if arg["required"] == true {
                        "required"
                    } else {
                        "optional"
                    };
                    writeln!(
                        output,
                        "- `{}` ({required}) — {}",
                        arg["name"].as_str().unwrap(),
                        arg["description"].as_str().unwrap_or_default()
                    )
                    .unwrap();
                }
            }
            if let Some(schema) = item.get("inputSchema") {
                let parameters = schema["properties"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(key, _)| {
                        if schema["required"]
                            .as_array()
                            .is_some_and(|keys| keys.iter().any(|k| k == key))
                        {
                            format!("**`{key}`**")
                        } else {
                            format!("`{key}`")
                        }
                    })
                    .collect::<Vec<_>>();
                if !parameters.is_empty() {
                    writeln!(
                        output,
                        "\nParameters (required in **bold**) — {}",
                        parameters.join(", ")
                    )
                    .unwrap();
                }
                writeln!(output, "\n<details><summary>Input schema</summary>\n\n```json\n{schema:#}\n```\n\n</details>").unwrap();
            }
        }
    }
    output
}

#[test]
fn reference_includes_each_mcp_entry_once() {
    let doc = markdown();
    for (count, list) in [
        (110usize, list_annotated_tools()),
        (7usize, mcp_resources_list()),
        (10usize, mcp_prompts_list()),
    ] {
        let entries = list.as_array().unwrap();
        assert_eq!(entries.len(), count);
        for item in entries {
            let title = format!("### `{}`\n", item["name"].as_str().unwrap());
            assert_eq!(doc.matches(&title).count(), 1, "{title}");
        }
    }
}
