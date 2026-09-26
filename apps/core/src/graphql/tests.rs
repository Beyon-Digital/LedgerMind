//! Schema-level contract tests: SDL parity against the captured goldens
//! (`tests/golden/`), plus error-class parity replays over the HTTP edge.

use super::build_schema;

// ---------------------------------------------------------------------------
// SDL normalization
//
// The mandate is semantic bit-parity: an identical type/field/argument
// surface. Generator-artifact differences are normalized on BOTH sides before
// diffing (each documented here):
//
// 1. `"""description"""` blocks — doc metadata (Rust doc comments on the Rust
//    side; scalar docs on the reference side) not part of the contract.
// 2. Built-in `directive @include/@skip/@specifiedBy` definitions — emitted
//    by async-graphql only; behaviorally implicit in both servers.
// 3. Explicit `= null` input defaults — per the GraphQL spec, `x: String =
//    null` and `x: String` are behaviorally identical.
// 4. Indentation style (spaces vs tabs) and type-block ordering — cosmetic.
// ---------------------------------------------------------------------------

fn strip_description_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("\"\"\"") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 3..];
        match after_open.find("\"\"\"") {
            Some(end) => rest = &after_open[end + 3..],
            // Unbalanced opener — keep the remainder verbatim.
            None => {
                out.push_str(after_open);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

fn normalize_sdl(sdl: &str) -> String {
    let stripped = strip_description_blocks(sdl);

    let mut blocks: Vec<Vec<String>> = Vec::new();
    for raw_line in stripped.lines() {
        let mut line = raw_line.trim().replace('\t', " ");
        if line.is_empty() || line == "}" {
            continue;
        }
        if line.starts_with("directive @") {
            continue;
        }
        // Inline specifiedBy on scalars: `scalar JSON @specifiedBy(url: "...")`
        if let Some(at) = line.find(" @specifiedBy(") {
            // cut through the balanced closing paren
            let rest = &line[at..];
            if let Some(close_rel) = rest.find(')') {
                line = format!("{}{}", &line[..at], &rest[close_rel + 1..])
                    .trim_end()
                    .to_string();
            }
        }
        line = line.replace(" = null", "");
        let starts_block = line.starts_with("type ")
            || line.starts_with("input ")
            || line.starts_with("scalar ")
            || line.starts_with("schema");
        if starts_block {
            blocks.push(vec![line]);
        } else if let Some(current) = blocks.last_mut() {
            current.push(line);
        }
    }

    let mut sorted_blocks: Vec<Vec<String>> = blocks
        .into_iter()
        .map(|mut b| {
            let header = b.remove(0);
            let mut rest = b;
            rest.sort();
            let mut out = vec![header];
            out.append(&mut rest);
            out
        })
        .collect();
    sorted_blocks.sort();

    sorted_blocks
        .iter()
        .map(|b| {
            let mut out = b[0].clone();
            for field in &b[1..] {
                out.push_str("\n  ");
                out.push_str(field);
            }
            out
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[test]
fn sdl_matches_golden() {
    let golden = include_str!("../../tests/golden/sdl.txt");
    let actual = build_schema().sdl();

    let norm_golden = normalize_sdl(golden);
    let norm_actual = normalize_sdl(&actual);

    if norm_golden != norm_actual {
        panic!(
            "SDL differs from golden.\n--- golden ---\n{norm_golden}\n--- actual ---\n{norm_actual}"
        );
    }
}
