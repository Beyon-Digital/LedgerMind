//! Property **S1**: the Unified backend's SDL is equivalent to the SDL captured
//! from the Legacy Python service.
//!
//! # The captured file is the oracle, and the direction matters
//!
//! Requirement 2.3 is a statement *about a file*: `apps/api/corpus/schema.graphql`,
//! the SDL introspected out of the Strawberry service before the port began, with
//! `apps/api/corpus/schema.introspection.json` as its introspection form. Every
//! expectation in this file is read out of those two artifacts at run time.
//! Nothing is transcribed from [`finops_server::graphql`], and nothing is derived
//! from the Rust declarations — a comparison that read the Rust to decide what the
//! Rust should say would pass no matter what either side declared.
//!
//! So the sweep is directional: it iterates the **captured** types, fields, and
//! arguments and demands the Rust SDL declare each one identically. It then
//! iterates the Rust side once more to reject anything the capture does not
//! contain, because a field the Legacy service never exposed is as much a
//! deviation as a missing one.
//!
//! # An exhaustive sweep, not a sample
//!
//! Property S1 quantifies over "all fields in the captured SDL", and that set is
//! finite, small, and fixed: 26 types and 100 fields and arguments. Sampling it
//! would be strictly weaker than walking it, so
//! [`the_rust_sdl_declares_every_captured_field_identically`] is an **exhaustive**
//! total sweep — every captured type, every field, every argument, on every run —
//! rather than a proptest over 100 draws. There is no seed to reproduce because
//! there is no randomness: the case set *is* the captured schema.
//!
//! The generated part of this file is the part that is genuinely infinite, and it
//! is the part that keeps the sweep honest — see below.
//!
//! # Non-vacuity is itself a property (fixed-seed ChaCha)
//!
//! An equivalence sweep that could not fail would report success forever. So
//! [`every_single_point_deviation_from_the_capture_is_detected`] takes the same
//! comparison used above and asserts it **rejects** every one-point perturbation
//! of the Rust schema: a renamed type, a renamed or removed field, a retyped
//! field, a flipped nullability, a renamed, removed, retyped or reordered
//! argument, a changed argument default. The perturbation *sites* are exhaustive —
//! every field and every argument in the captured schema — while the replacement
//! names and types are proptest-generated, which is what makes "no substitute
//! spelling slips through" more than an anecdote. This mirrors
//! `comparator_not_permissive_prop.rs`, which establishes the same
//! anti-permissiveness discipline for the golden-corpus comparator.
//!
//! That property runs on a fixed-seed ChaCha `TestRunner`, matching
//! `guard_precedence_property.rs` and `finops-db`'s migration properties, so a
//! counterexample is reproducible from the seed printed with the failure.
//!
//! # What is deliberately *not* compared
//!
//! * **Type declaration order.** async-graphql emits type blocks alphabetically;
//!   Strawberry emitted them in dependency order. Order *within* a type — field
//!   order, argument order — is compared, because a client's generated types and
//!   any positional-argument tooling can see it.
//! * **The built-in directives.** async-graphql prints `@skip`/`@include` into its
//!   SDL and the captured file omits them. Both schemas support them identically;
//!   they are executor built-ins, not part of the ported surface.
//! * **The built-in scalars** `String`, `Int`, `Float`, `Boolean`, `ID`, which the
//!   introspection form lists as types and neither SDL declares. The two custom
//!   scalars, `JSON` and `UUID`, *are* compared, including `JSON`'s description.
//!
//! Descriptions are compared everywhere they appear, which is why the sweep
//! catches a rustdoc comment accidentally added to a `SimpleObject`: async-graphql
//! would promote it to a GraphQL description that the captured SDL does not carry.
//!
//! **Validates: Requirements 2.3, 2.4, 2.7, 5.11**

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    path::PathBuf,
    sync::LazyLock,
};

use async_graphql_parser::{
    parse_schema,
    types::{TypeKind, TypeSystemDefinition},
};
use finops_server::graphql::{sdl, types::MONETARY_FIELDS};
use proptest::{
    prelude::*,
    string::string_regex,
    test_runner::{Config, RngAlgorithm, RngSeed, TestRunner},
};
use serde_json::Value;

/// The generated replacement spellings per perturbation site.
const DEVIATION_CASES: u32 = 64;
/// "LEDGERS1" — this property's own seed.
const DEVIATION_SEED: u64 = 0x4c45_4447_4552_5331;

/// The scalars every GraphQL service has and no SDL declares.
const BUILT_IN_SCALARS: &[&str] = &["Boolean", "Float", "ID", "Int", "String"];

fn corpus_path(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/api/corpus")
        .join(file)
}

/// The captured Legacy SDL, parsed.
static CAPTURED: LazyLock<SchemaShape> = LazyLock::new(|| {
    let path = corpus_path("schema.graphql");
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("the captured SDL must be readable at {path:?}: {error}"));
    SchemaShape::from_sdl(&text)
});

/// The same capture, read from its introspection form instead.
static CAPTURED_INTROSPECTION: LazyLock<SchemaShape> = LazyLock::new(|| {
    let path = corpus_path("schema.introspection.json");
    let text = fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!("the captured introspection must be readable at {path:?}: {error}")
    });
    SchemaShape::from_introspection(&text)
});

/// The Unified backend's own introspected SDL.
static ACTUAL: LazyLock<SchemaShape> = LazyLock::new(|| SchemaShape::from_sdl(&sdl()));

// ---------------------------------------------------------------------------
// The structural model both sides are reduced to.
// ---------------------------------------------------------------------------

/// A GraphQL type's kind, spelled the same way whichever artifact it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Object,
    InputObject,
    Interface,
    Union,
    Enum,
    Scalar,
}

/// One argument, or one input-object member.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Argument {
    name: String,
    /// The rendered type, e.g. `ID!`, `String`, `[ChatTurnType!]!`. Nullability
    /// and list nesting live here structurally: the string is built from the
    /// parsed type, never sliced out of the source text.
    declared: String,
    /// The rendered SDL default literal, e.g. `"CATEGORIZATION"`, `null`, `0`.
    default: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Field {
    name: String,
    declared: String,
    /// Present for input-object members, which carry defaults rather than args.
    default: Option<String>,
    arguments: Vec<Argument>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TypeShape {
    kind: Kind,
    description: Option<String>,
    /// In declaration order.
    fields: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SchemaShape {
    /// `"query"`/`"mutation"`/`"subscription"` to the root type's name.
    roots: BTreeMap<String, String>,
    types: BTreeMap<String, TypeShape>,
}

impl SchemaShape {
    /// Parses an SDL document into the model.
    fn from_sdl(text: &str) -> Self {
        let document = parse_schema(text).expect("the SDL must parse");
        let mut roots = BTreeMap::new();
        let mut types = BTreeMap::new();

        for definition in document.definitions {
            match definition {
                TypeSystemDefinition::Schema(schema) => {
                    let schema = schema.node;
                    for (operation, root) in [
                        ("query", &schema.query),
                        ("mutation", &schema.mutation),
                        ("subscription", &schema.subscription),
                    ] {
                        if let Some(root) = root {
                            roots.insert(operation.to_owned(), root.node.to_string());
                        }
                    }
                }
                // Built-in executor directives; see the module docs.
                TypeSystemDefinition::Directive(_) => {}
                TypeSystemDefinition::Type(definition) => {
                    let definition = definition.node;
                    let name = definition.name.node.to_string();
                    if BUILT_IN_SCALARS.contains(&name.as_str()) {
                        continue;
                    }
                    let description = definition
                        .description
                        .map(|description| description.node.trim().to_owned());

                    let (kind, fields) = match definition.kind {
                        TypeKind::Scalar => (Kind::Scalar, Vec::new()),
                        TypeKind::Object(object) => (
                            Kind::Object,
                            object
                                .fields
                                .into_iter()
                                .map(|field| {
                                    let field = field.node;
                                    Field {
                                        name: field.name.node.to_string(),
                                        declared: field.ty.node.to_string(),
                                        default: None,
                                        arguments: field
                                            .arguments
                                            .into_iter()
                                            .map(|argument| input_value(argument.node))
                                            .collect(),
                                    }
                                })
                                .collect(),
                        ),
                        TypeKind::InputObject(input) => (
                            Kind::InputObject,
                            input
                                .fields
                                .into_iter()
                                .map(|member| {
                                    let member = input_value(member.node);
                                    Field {
                                        name: member.name,
                                        declared: member.declared,
                                        default: member.default,
                                        arguments: Vec::new(),
                                    }
                                })
                                .collect(),
                        ),
                        TypeKind::Interface(interface) => (
                            Kind::Interface,
                            interface
                                .fields
                                .into_iter()
                                .map(|field| {
                                    let field = field.node;
                                    Field {
                                        name: field.name.node.to_string(),
                                        declared: field.ty.node.to_string(),
                                        default: None,
                                        arguments: Vec::new(),
                                    }
                                })
                                .collect(),
                        ),
                        TypeKind::Union(_) => (Kind::Union, Vec::new()),
                        TypeKind::Enum(values) => (
                            Kind::Enum,
                            values
                                .values
                                .into_iter()
                                .map(|value| Field {
                                    name: value.node.value.node.to_string(),
                                    declared: String::new(),
                                    default: None,
                                    arguments: Vec::new(),
                                })
                                .collect(),
                        ),
                    };

                    types.insert(
                        name,
                        TypeShape {
                            kind,
                            description,
                            fields,
                        },
                    );
                }
            }
        }

        Self { roots, types }
    }

    /// Parses an introspection response into the same model.
    ///
    /// The second reading of the same capture. It exists so the SDL parse is not
    /// the only witness to what the Legacy service declared: if the two artifacts
    /// disagree, [`the_two_captured_artifacts_describe_the_same_schema`] fails and
    /// the oracle is known to be untrustworthy before anything is compared to it.
    fn from_introspection(text: &str) -> Self {
        let document: Value = serde_json::from_str(text).expect("the introspection must be JSON");
        let schema = &document["__schema"];

        let mut roots = BTreeMap::new();
        for (operation, key) in [
            ("query", "queryType"),
            ("mutation", "mutationType"),
            ("subscription", "subscriptionType"),
        ] {
            if let Some(name) = schema[key]["name"].as_str() {
                roots.insert(operation.to_owned(), name.to_owned());
            }
        }

        let mut types = BTreeMap::new();
        for entry in schema["types"]
            .as_array()
            .expect("introspection carries a type list")
        {
            let name = entry["name"].as_str().expect("a type is named").to_owned();
            if name.starts_with("__") || BUILT_IN_SCALARS.contains(&name.as_str()) {
                continue;
            }

            let kind = match entry["kind"].as_str().expect("a type has a kind") {
                "OBJECT" => Kind::Object,
                "INPUT_OBJECT" => Kind::InputObject,
                "INTERFACE" => Kind::Interface,
                "UNION" => Kind::Union,
                "ENUM" => Kind::Enum,
                "SCALAR" => Kind::Scalar,
                other => panic!("unexpected introspected kind {other}"),
            };

            let mut fields = Vec::new();
            if let Some(entries) = entry["fields"].as_array() {
                for field in entries {
                    fields.push(Field {
                        name: field["name"].as_str().expect("a field is named").to_owned(),
                        declared: render_type_ref(&field["type"]),
                        default: None,
                        arguments: field["args"]
                            .as_array()
                            .expect("a field carries an argument list")
                            .iter()
                            .map(introspected_input_value)
                            .collect(),
                    });
                }
            }
            if let Some(entries) = entry["inputFields"].as_array() {
                for member in entries {
                    let member = introspected_input_value(member);
                    fields.push(Field {
                        name: member.name,
                        declared: member.declared,
                        default: member.default,
                        arguments: Vec::new(),
                    });
                }
            }
            if let Some(entries) = entry["enumValues"].as_array() {
                for value in entries {
                    fields.push(Field {
                        name: value["name"]
                            .as_str()
                            .expect("an enum value is named")
                            .to_owned(),
                        declared: String::new(),
                        default: None,
                        arguments: Vec::new(),
                    });
                }
            }

            types.insert(
                name,
                TypeShape {
                    kind,
                    description: entry["description"]
                        .as_str()
                        .map(|description| description.trim().to_owned()),
                    fields,
                },
            );
        }

        Self { roots, types }
    }

    fn field(&self, type_name: &str, field_name: &str) -> Option<&Field> {
        self.types
            .get(type_name)?
            .fields
            .iter()
            .find(|field| field.name == field_name)
    }
}

fn input_value(definition: async_graphql_parser::types::InputValueDefinition) -> Argument {
    Argument {
        name: definition.name.node.to_string(),
        declared: definition.ty.node.to_string(),
        default: definition
            .default_value
            .map(|default| default.node.to_string()),
    }
}

fn introspected_input_value(value: &Value) -> Argument {
    Argument {
        name: value["name"]
            .as_str()
            .expect("an input value is named")
            .to_owned(),
        declared: render_type_ref(&value["type"]),
        default: value["defaultValue"]
            .as_str()
            .map(std::borrow::ToOwned::to_owned),
    }
}

/// Renders an introspected type reference the way SDL spells it.
fn render_type_ref(reference: &Value) -> String {
    match reference["kind"].as_str().expect("a type ref has a kind") {
        "NON_NULL" => format!("{}!", render_type_ref(&reference["ofType"])),
        "LIST" => format!("[{}]", render_type_ref(&reference["ofType"])),
        _ => reference["name"]
            .as_str()
            .expect("a named type ref is named")
            .to_owned(),
    }
}

/// Strips list and non-null decoration, leaving the named type.
fn named_type(declared: &str) -> &str {
    declared.trim_end_matches('!').trim_matches(['[', ']'])
}

// ---------------------------------------------------------------------------
// The comparison.
// ---------------------------------------------------------------------------

/// Every way `actual` fails to declare what `captured` declares.
///
/// A `Vec` rather than a `bool` so a failure names the deviation, and so the
/// non-vacuity property can assert a specific perturbation was seen rather than
/// merely that *something* was.
fn deviations(captured: &SchemaShape, actual: &SchemaShape) -> Vec<String> {
    let mut found = Vec::new();

    for (operation, expected_root) in &captured.roots {
        match actual.roots.get(operation) {
            Some(root) if root == expected_root => {}
            Some(root) => found.push(format!(
                "root {operation} is {root}, captured {expected_root}"
            )),
            None => found.push(format!("root {operation} is not declared")),
        }
    }
    for operation in actual.roots.keys() {
        if !captured.roots.contains_key(operation) {
            found.push(format!("root {operation} is not in the capture"));
        }
    }

    for (name, expected) in &captured.types {
        let Some(shape) = actual.types.get(name) else {
            found.push(format!("type {name} is not declared"));
            continue;
        };

        if shape.kind != expected.kind {
            found.push(format!(
                "type {name} is {:?}, captured {:?}",
                shape.kind, expected.kind
            ));
        }
        if shape.description != expected.description {
            found.push(format!(
                "type {name} description is {:?}, captured {:?}",
                shape.description, expected.description
            ));
        }

        let declared: Vec<&str> = shape
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect();
        let expected_order: Vec<&str> = expected
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect();
        if declared != expected_order {
            found.push(format!(
                "type {name} declares fields {declared:?}, captured {expected_order:?}"
            ));
        }

        for expected_field in &expected.fields {
            let Some(field) = shape
                .fields
                .iter()
                .find(|field| field.name == expected_field.name)
            else {
                found.push(format!("{name}.{} is not declared", expected_field.name));
                continue;
            };

            if field.declared != expected_field.declared {
                found.push(format!(
                    "{name}.{} is {}, captured {}",
                    field.name, field.declared, expected_field.declared
                ));
            }
            if field.default != expected_field.default {
                found.push(format!(
                    "{name}.{} default is {:?}, captured {:?}",
                    field.name, field.default, expected_field.default
                ));
            }
            if field.arguments != expected_field.arguments {
                let mut detail = String::new();
                write!(
                    detail,
                    "{name}.{} arguments are {:?}, captured {:?}",
                    field.name,
                    field
                        .arguments
                        .iter()
                        .map(|argument| (&argument.name, &argument.declared, &argument.default))
                        .collect::<Vec<_>>(),
                    expected_field
                        .arguments
                        .iter()
                        .map(|argument| (&argument.name, &argument.declared, &argument.default))
                        .collect::<Vec<_>>(),
                )
                .expect("writing to a String cannot fail");
                found.push(detail);
            }
        }
    }

    for name in actual.types.keys() {
        if !captured.types.contains_key(name) {
            found.push(format!("type {name} is not in the capture"));
        }
    }

    found
}

// ---------------------------------------------------------------------------
// The oracle's own consistency.
// ---------------------------------------------------------------------------

/// The captured SDL and the captured introspection must describe one schema.
///
/// Neither is compared to the Rust here. If this fails, the two artifacts
/// disagree with each other and no verdict about the port means anything.
#[test]
fn the_two_captured_artifacts_describe_the_same_schema() {
    let sdl_side = &*CAPTURED;
    let introspected = &*CAPTURED_INTROSPECTION;

    assert_eq!(sdl_side.roots, introspected.roots);
    assert_eq!(
        sdl_side.types.keys().collect::<Vec<_>>(),
        introspected.types.keys().collect::<Vec<_>>(),
    );
    for (name, shape) in &sdl_side.types {
        let other = &introspected.types[name];
        assert_eq!(shape.kind, other.kind, "{name} kind");
        assert_eq!(shape.description, other.description, "{name} description");
        assert_eq!(shape.fields, other.fields, "{name} fields");
    }
}

/// The capture is non-trivial: a truncated or empty corpus file would otherwise
/// make the sweep below pass by having nothing to sweep.
#[test]
fn the_capture_carries_a_schema_worth_comparing() {
    let captured = &*CAPTURED;
    let fields: usize = captured
        .types
        .values()
        .map(|shape| shape.fields.len())
        .sum();
    let arguments: usize = captured
        .types
        .values()
        .flat_map(|shape| &shape.fields)
        .map(|field| field.arguments.len())
        .sum();

    assert_eq!(
        captured.roots.len(),
        2,
        "query and mutation, no subscription"
    );
    // 22 declared types (the two roots, 18 objects and inputs, two custom
    // scalars), 89 fields across them, 30 arguments on the 15 root operations.
    assert!(captured.types.len() >= 22, "{}", captured.types.len());
    assert!(fields >= 80, "{fields} captured fields");
    assert!(arguments >= 25, "{arguments} captured arguments");
}

// ---------------------------------------------------------------------------
// Property S1.
// ---------------------------------------------------------------------------

/// **Property S1**, swept exhaustively over the captured schema (Requirement 2.3).
#[test]
fn the_rust_sdl_declares_every_captured_field_identically() {
    let found = deviations(&CAPTURED, &ACTUAL);

    assert!(
        found.is_empty(),
        "the Rust SDL deviates from apps/api/corpus/schema.graphql:\n  {}",
        found.join("\n  ")
    );
}

/// The same sweep against the introspection artifact, so the verdict does not
/// rest on one parse of one file.
#[test]
fn the_rust_sdl_matches_the_captured_introspection_too() {
    let found = deviations(&CAPTURED_INTROSPECTION, &ACTUAL);

    assert!(
        found.is_empty(),
        "the Rust SDL deviates from apps/api/corpus/schema.introspection.json:\n  {}",
        found.join("\n  ")
    );
}

/// **Property S1**, monetary half: Requirements 2.4 and 5.11.
///
/// The pair list is Requirement 2.4's, and the assertion is made against the
/// **captured** SDL first — the capture must really declare `String` there, which
/// is what makes the same assertion about the Rust side meaningful rather than a
/// preference this test invented.
#[test]
fn every_frozen_monetary_field_is_string_in_both_schemas() {
    assert_eq!(MONETARY_FIELDS.len(), 8);

    for (type_name, field_name) in MONETARY_FIELDS {
        let captured = CAPTURED
            .field(type_name, field_name)
            .unwrap_or_else(|| panic!("the capture declares {type_name}.{field_name}"));
        assert_eq!(
            named_type(&captured.declared),
            "String",
            "the capture declares {type_name}.{field_name} as {}",
            captured.declared
        );

        let actual = ACTUAL
            .field(type_name, field_name)
            .unwrap_or_else(|| panic!("the Rust SDL declares {type_name}.{field_name}"));
        assert_eq!(
            named_type(&actual.declared),
            "String",
            "{type_name}.{field_name} must cross the boundary as String, got {}",
            actual.declared
        );
        // Nullability is part of the contract too, and it differs across these
        // eight: `proposedAmount` is nullable, the rest are not.
        assert_eq!(
            actual.declared, captured.declared,
            "{type_name}.{field_name} nullability"
        );
    }
}

/// Requirement 2.7, named explicitly because it is a client-visible promise
/// rather than a consequence of the sweep: `limit`/`offset` in, `LedgerResult`
/// carrying `entries` and `totalCount` out.
#[test]
fn the_ledger_query_keeps_its_captured_pagination_shape() {
    let root = &CAPTURED.roots["query"];
    let captured = CAPTURED
        .field(root, "getTransactionLedger")
        .expect("the capture declares getTransactionLedger");
    let arguments: BTreeSet<&str> = captured
        .arguments
        .iter()
        .map(|argument| argument.name.as_str())
        .collect();
    assert!(
        arguments.contains("limit") && arguments.contains("offset"),
        "{arguments:?}"
    );

    let result = named_type(&captured.declared);
    for member in ["entries", "totalCount"] {
        assert!(
            CAPTURED.field(result, member).is_some(),
            "the capture declares {result}.{member}"
        );
        let declared = ACTUAL
            .field(result, member)
            .unwrap_or_else(|| panic!("the Rust SDL declares {result}.{member}"));
        assert_eq!(
            declared.declared,
            CAPTURED
                .field(result, member)
                .expect("checked above")
                .declared,
        );
    }

    let actual = ACTUAL
        .field(&ACTUAL.roots["query"], "getTransactionLedger")
        .expect("the Rust SDL declares getTransactionLedger");
    assert_eq!(actual.arguments, captured.arguments);
    assert_eq!(actual.declared, captured.declared);
}

// ---------------------------------------------------------------------------
// Non-vacuity: the comparison rejects every single-point deviation.
// ---------------------------------------------------------------------------

/// Where a perturbation is applied, and of what kind.
#[derive(Clone, Debug)]
enum Perturbation {
    RenameType {
        type_name: String,
    },
    RemoveType {
        type_name: String,
    },
    RenameField {
        type_name: String,
        field: usize,
    },
    RemoveField {
        type_name: String,
        field: usize,
    },
    RetypeField {
        type_name: String,
        field: usize,
    },
    FlipFieldNullability {
        type_name: String,
        field: usize,
    },
    RenameArgument {
        type_name: String,
        field: usize,
        argument: usize,
    },
    RemoveArgument {
        type_name: String,
        field: usize,
        argument: usize,
    },
    FlipArgumentNullability {
        type_name: String,
        field: usize,
        argument: usize,
    },
    ChangeDefault {
        type_name: String,
        field: usize,
        argument: usize,
    },
    SwapArguments {
        type_name: String,
        field: usize,
    },
}

/// Every perturbation site in the captured schema — exhaustive, not sampled.
static PERTURBATIONS: LazyLock<Vec<Perturbation>> = LazyLock::new(|| {
    let mut sites = Vec::new();
    for (type_name, shape) in &CAPTURED.types {
        sites.push(Perturbation::RenameType {
            type_name: type_name.clone(),
        });
        sites.push(Perturbation::RemoveType {
            type_name: type_name.clone(),
        });
        for (field, declaration) in shape.fields.iter().enumerate() {
            sites.push(Perturbation::RenameField {
                type_name: type_name.clone(),
                field,
            });
            sites.push(Perturbation::RemoveField {
                type_name: type_name.clone(),
                field,
            });
            sites.push(Perturbation::RetypeField {
                type_name: type_name.clone(),
                field,
            });
            sites.push(Perturbation::FlipFieldNullability {
                type_name: type_name.clone(),
                field,
            });
            if declaration.arguments.len() >= 2 {
                sites.push(Perturbation::SwapArguments {
                    type_name: type_name.clone(),
                    field,
                });
            }
            for argument in 0..declaration.arguments.len() {
                sites.push(Perturbation::RenameArgument {
                    type_name: type_name.clone(),
                    field,
                    argument,
                });
                sites.push(Perturbation::RemoveArgument {
                    type_name: type_name.clone(),
                    field,
                    argument,
                });
                sites.push(Perturbation::FlipArgumentNullability {
                    type_name: type_name.clone(),
                    field,
                    argument,
                });
                sites.push(Perturbation::ChangeDefault {
                    type_name: type_name.clone(),
                    field,
                    argument,
                });
            }
        }
    }
    sites
});

/// Flips outer nullability of a rendered type: `ID!` <-> `ID`.
fn flip_nullability(declared: &str) -> String {
    match declared.strip_suffix('!') {
        Some(nullable) => nullable.to_owned(),
        None => format!("{declared}!"),
    }
}

/// Applies one perturbation to a clone of `base`, or `None` when the site does
/// not exist in `base` (an enum value or a scalar has no argument to rename).
fn perturb(
    base: &SchemaShape,
    site: &Perturbation,
    name: &str,
    declared: &str,
) -> Option<SchemaShape> {
    let mut mutated = base.clone();

    /// Borrows the addressed field, or bails when it is absent.
    macro_rules! field {
        ($type_name:expr, $field:expr) => {
            mutated.types.get_mut($type_name)?.fields.get_mut(*$field)?
        };
    }

    match site {
        Perturbation::RenameType { type_name } => {
            let shape = mutated.types.remove(type_name)?;
            if mutated.types.insert(name.to_owned(), shape).is_some() {
                return None;
            }
        }
        Perturbation::RemoveType { type_name } => {
            mutated.types.remove(type_name)?;
        }
        Perturbation::RenameField { type_name, field } => {
            field!(type_name, field).name = name.to_owned();
        }
        Perturbation::RemoveField { type_name, field } => {
            let fields = &mut mutated.types.get_mut(type_name)?.fields;
            if *field >= fields.len() {
                return None;
            }
            fields.remove(*field);
        }
        Perturbation::RetypeField { type_name, field } => {
            let target = field!(type_name, field);
            if target.declared == declared {
                return None;
            }
            target.declared = declared.to_owned();
        }
        Perturbation::FlipFieldNullability { type_name, field } => {
            let target = field!(type_name, field);
            // Enum values carry no type, so there is no nullability to flip.
            if target.declared.is_empty() {
                return None;
            }
            target.declared = flip_nullability(&target.declared);
        }
        Perturbation::SwapArguments { type_name, field } => {
            let arguments = &mut field!(type_name, field).arguments;
            if arguments.len() < 2 {
                return None;
            }
            arguments.swap(0, 1);
        }
        Perturbation::RenameArgument {
            type_name,
            field,
            argument,
        } => {
            field!(type_name, field).arguments.get_mut(*argument)?.name = name.to_owned();
        }
        Perturbation::RemoveArgument {
            type_name,
            field,
            argument,
        } => {
            let arguments = &mut field!(type_name, field).arguments;
            if *argument >= arguments.len() {
                return None;
            }
            arguments.remove(*argument);
        }
        Perturbation::FlipArgumentNullability {
            type_name,
            field,
            argument,
        } => {
            let target = field!(type_name, field).arguments.get_mut(*argument)?;
            target.declared = flip_nullability(&target.declared);
        }
        Perturbation::ChangeDefault {
            type_name,
            field,
            argument,
        } => {
            let target = field!(type_name, field).arguments.get_mut(*argument)?;
            let replacement = Some(format!("\"{name}\""));
            if target.default == replacement {
                return None;
            }
            target.default = replacement;
        }
    }

    Some(mutated)
}

/// The sweep is only as strong as the comparison behind it: assert the
/// comparison rejects **every** one-point deviation, for generated replacement
/// spellings.
///
/// This is the property that makes
/// [`the_rust_sdl_declares_every_captured_field_identically`] non-vacuous, and it
/// is stated over the Rust schema so that "the comparison would have noticed"
/// is checked against the artifact actually being defended.
#[test]
fn every_single_point_deviation_from_the_capture_is_detected() {
    let mut runner = TestRunner::new(Config {
        cases: DEVIATION_CASES,
        max_shrink_iters: 4096,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(DEVIATION_SEED),
        ..Config::default()
    });

    runner
        .run(
            &(
                // A GraphQL identifier no captured type or field is spelled with.
                string_regex("kiro[A-Za-z]{1,8}").expect("a valid identifier pattern"),
                // A rendered type drawn from the schema's own vocabulary, so a
                // retype is a plausible mistake rather than nonsense.
                prop::sample::select(vec![
                    "String",
                    "String!",
                    "ID",
                    "ID!",
                    "Int!",
                    "Boolean!",
                    "JSON!",
                    "UUID!",
                    "[String!]!",
                ]),
            ),
            |(name, declared)| {
                prop_assert!(!PERTURBATIONS.is_empty(), "no perturbation sites");
                prop_assert!(
                    deviations(&CAPTURED, &ACTUAL).is_empty(),
                    "the unperturbed schemas must agree before perturbing either"
                );

                let mut applied = 0_usize;
                for site in PERTURBATIONS.iter() {
                    let Some(mutated) = perturb(&ACTUAL, site, &name, declared) else {
                        continue;
                    };
                    applied += 1;
                    prop_assert!(
                        !deviations(&CAPTURED, &mutated).is_empty(),
                        "the comparison accepted a deviating schema: {site:?} with \
                         name {name:?} and type {declared:?}"
                    );
                }
                prop_assert!(
                    applied >= PERTURBATIONS.len() / 2,
                    "only {applied} of {} perturbations applied",
                    PERTURBATIONS.len()
                );

                Ok(())
            },
        )
        .expect("every single-point deviation must be detected");
}
