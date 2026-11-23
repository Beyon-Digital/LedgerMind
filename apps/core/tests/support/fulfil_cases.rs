//! Shared proofs for fulfilment that moves stock (roadmap Phase 6,
//! `.kiro/specs/inventory-orders/`), slice S8. A child module of
//! `sales_deliveries_cases.rs`, so it is included by both
//! `tests/inventory_orders_db.rs` (any Postgres, proptest drives the generated
//! scenarios) and `tests-container/tests/inventory_orders.rs` (Docker suite,
//! which walks a fixed spread of the same scenario space). It reuses the order
//! and delivery cases' tenant, world, customers, items and plumbing.
//!
//! The invoices here are drafted directly with catalog items (no `sales-line:`
//! reference), so their stock lines are the ones `commercial.document.fulfill`
//! delivers. Every receipt is at one cost per base unit, so the value of any
//! quantity is its base quantity times that cost, and what a delivery or a
//! return posts can be written down without running the costing code again.

use super::*;

// ---------------------------------------------------------------------------
// building an issued invoice and reading its fulfilment
// ---------------------------------------------------------------------------

/// An issued invoice: its header, its number, and its lines' ids in line order.
struct Invoice {
    header: Uuid,
    number: String,
    lines: Vec<Uuid>,
}

/// Draft and issue an invoice over `(kind, quantity)` lines for the S6 customer.
async fn issued_invoice(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    lines: &[(Kind, i64)],
    tag: &str,
) -> Invoice {
    let draft_lines = lines
        .iter()
        .enumerate()
        .map(|(i, (kind, qty))| {
            let (catalog, uom, name) = match kind {
                Kind::Stock => (s6.cat_stock, None, "Widget"),
                Kind::Box => (s6.cat_box, Some("BOX".to_string()), "Gadget"),
                Kind::Plain => (s6.cat_plain, None, "Cable"),
            };
            dty::DraftLineSpec {
                catalog_item_id: Some(catalog),
                description: format!("{name} line {}", i + 1),
                quantity: dec(*qty).to_string(),
                unit_price: price_of(i),
                uom_code: uom,
                discount_percent: None,
                tax_code: None,
                tax_mode: None,
                account_id: None,
                dimension_set_id: None,
                source_line_ref: None,
                tax: Default::default(),
            }
        })
        .collect();
    let header = json_uuid(
        &committed(
            &docs::draft_document(
                reg,
                &t.ctx,
                &format!("{tag}-draft"),
                dty::DraftSpec {
                    kind: dty::DocumentKind::Invoice,
                    party_id: s6.customer,
                    book_id: w.book,
                    series_id: None,
                    currency: "EUR".into(),
                    payment_terms_id: None,
                    due_date: None,
                    original_header_id: None,
                    independent_credit_reason: None,
                    doc_discount_percent: None,
                    doc_discount_amount: None,
                    memo: "fulfilment".into(),
                    source_channel: "API".into(),
                    lines: draft_lines,
                    tax: Default::default(),
                },
            )
            .await,
            "the invoice draft",
        )["header_id"],
    );
    let issued = committed(
        &issue_invoice(reg, t, w, header, &format!("{tag}-issue")).await,
        "the invoice issue",
    );
    let ids = scalar(
        reg,
        t,
        &format!(
            "SELECT string_agg(line_id::text, ',' ORDER BY ordinal) \
             FROM commercial_lines_v2 WHERE header_id = '{header}'"
        ),
    )
    .await;
    Invoice {
        header,
        number: issued["document_number"].as_str().unwrap().to_string(),
        lines: ids.split(',').map(|s| s.parse().unwrap()).collect(),
    }
}

/// The invoice's fulfilment row.
#[derive(Debug, Clone, PartialEq)]
struct Fulfilment {
    state: String,
    quantity: Decimal,
    ordered: Decimal,
    version: i64,
}

async fn fulfilment(reg: &DbRegistry, t: &Tenant, header: Uuid) -> Fulfilment {
    let row = scalar(
        reg,
        t,
        &format!(
            "SELECT state || '|' || quantity_fulfilled || '|' || quantity_ordered || '|' || row_version \
             FROM commercial_document_fulfillments WHERE header_id = '{header}'"
        ),
    )
    .await;
    let p: Vec<&str> = row.split('|').collect();
    Fulfilment {
        state: p[0].to_string(),
        quantity: d(p[1]),
        ordered: d(p[2]),
        version: p[3].parse().unwrap(),
    }
}

fn state_enum(state: &str) -> dty::FulfillmentState {
    match state {
        "NOT_STARTED" => dty::FulfillmentState::NotStarted,
        "PARTIAL" => dty::FulfillmentState::Partial,
        "FULFILLED" => dty::FulfillmentState::Fulfilled,
        "CANCELLED" => dty::FulfillmentState::Cancelled,
        other => panic!("unknown fulfilment state {other}"),
    }
}

/// A fulfil call delivering `(line index, quantity)` pairs from `site`. The
/// caller's `quantity_fulfilled` is left at zero: for a call that moves stock
/// it is derived and not read.
fn fulfil_spec(
    w: &World,
    invoice: &Invoice,
    version: i64,
    state: &str,
    lines: &[(usize, i64)],
    site: Option<Uuid>,
) -> dty::FulfillSpec {
    dty::FulfillSpec {
        header_id: invoice.header,
        expected_fulfillment_version: version,
        state: state_enum(state),
        quantity_fulfilled: Decimal::ZERO,
        lines: lines
            .iter()
            .map(|(i, qty)| dty::FulfillLineSpec {
                line_id: invoice.lines[*i],
                qty: dec(*qty),
            })
            .collect(),
        warehouse_id: site,
        location_id: None,
        delivery_date: Some(day()),
        book_id: Some(w.book),
    }
}

async fn fulfil(
    reg: &DbRegistry,
    t: &Tenant,
    spec: dty::FulfillSpec,
    key: &str,
) -> Result<Execution, DocumentError> {
    docs::fulfill_document(reg, &t.ctx, key, spec).await
}

/// Everything a fulfil call or a return writes or moves, and the fulfilment
/// row, as one string a refused step must leave exactly as it was.
async fn snapshot(reg: &DbRegistry, t: &Tenant, site: Uuid, invoice: &Invoice) -> String {
    format!(
        "{}|{}|{:?}",
        s7_counts(reg, t).await,
        stock_state(reg, t, site).await,
        fulfilment(reg, t, invoice.header).await
    )
}

/// The journals a command's result names.
fn journals_of(result: &Json) -> Vec<Uuid> {
    result["journals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| json_uuid(&j["journal_id"]))
        .collect()
}

// ---------------------------------------------------------------------------
// Property 11: fulfilment state is derived and monotonic
// ---------------------------------------------------------------------------

/// One generated life of an invoice: its lines `(kind, quantity)` and a script of
/// steps `(operation, a, b)`:
///
/// - 0: deliver a share of what is left on each stock line;
/// - 1: ask for one more than is left on a line;
/// - 2: return part of one delivered line;
/// - 3: call without lines;
/// - 4: call with the wrong state.
#[derive(Clone, Debug)]
pub struct P11Scenario {
    pub lines: Vec<(u8, u8)>,
    pub steps: Vec<(u8, u8, u8)>,
}

impl P11Scenario {
    /// A fixed spread: every one-line and two-line mix of kinds, each driven by
    /// scripts that cover a delivery in one go, in parts, with returns before
    /// and after the invoice is fulfilled, and every refusal.
    pub fn all() -> Vec<P11Scenario> {
        let mut mixes: Vec<Vec<(u8, u8)>> = (0u8..3).map(|k| vec![(k, k + 1)]).collect();
        for a in 0u8..3 {
            for b in 0u8..3 {
                mixes.push(vec![(a, 2 + a), (b, 1 + b)]);
            }
        }
        let scripts: Vec<Vec<(u8, u8, u8)>> = vec![
            vec![(0, 3, 0)],
            vec![(0, 0, 0), (0, 1, 0), (0, 2, 0), (0, 3, 0), (0, 0, 0)],
            vec![
                (0, 0, 0),
                (2, 0, 0),
                (0, 1, 0),
                (2, 1, 1),
                (0, 2, 0),
                (0, 3, 0),
            ],
            vec![
                (0, 3, 0),
                (2, 0, 3),
                (2, 1, 5),
                (3, 0, 0),
                (4, 0, 0),
                (1, 0, 0),
            ],
            vec![
                (1, 0, 0),
                (3, 0, 0),
                (4, 1, 0),
                (0, 0, 0),
                (1, 1, 0),
                (4, 2, 0),
            ],
            vec![
                (2, 0, 0),
                (0, 0, 1),
                (4, 0, 0),
                (2, 2, 2),
                (1, 0, 0),
                (0, 3, 0),
                (3, 0, 0),
            ],
        ];
        mixes
            .into_iter()
            .flat_map(|lines| {
                scripts.iter().map(move |steps| P11Scenario {
                    lines: lines.clone(),
                    steps: steps.clone(),
                })
            })
            .collect()
    }
}

/// A line of a delivery in the model: (invoice line index, quantity, delivery
/// line, quantity returned so far).
type DeliveredLine = (usize, i64, Uuid, i64);

/// The model of an invoice: what each line holds, and what has been delivered
/// and returned of it. The derivation of the state is written out here again.
#[derive(Clone)]
struct Model {
    kinds: Vec<(Kind, i64)>,
    delivered: Vec<i64>,
    returned: Vec<i64>,
    /// Delivered lines, one entry per delivery.
    deliveries: Vec<(Uuid, Vec<DeliveredLine>)>,
}

impl Model {
    fn new(kinds: &[(Kind, i64)]) -> Model {
        Model {
            kinds: kinds.to_vec(),
            delivered: vec![0; kinds.len()],
            returned: vec![0; kinds.len()],
            deliveries: Vec::new(),
        }
    }

    fn stock(&self) -> Vec<usize> {
        (0..self.kinds.len())
            .filter(|i| self.kinds[*i].0.is_stock())
            .collect()
    }

    fn remaining(&self, i: usize) -> i64 {
        self.kinds[i].1 - self.delivered[i]
    }

    /// NOT_STARTED when nothing is delivered, FULFILLED when every stock line is
    /// delivered in full, PARTIAL otherwise. Returns do not enter.
    fn state(&self) -> &'static str {
        let stock = self.stock();
        if stock.iter().all(|i| self.delivered[*i] == 0) {
            "NOT_STARTED"
        } else if stock.iter().all(|i| self.delivered[*i] == self.kinds[*i].1) {
            "FULFILLED"
        } else {
            "PARTIAL"
        }
    }

    fn progress(&self) -> i64 {
        self.stock().iter().map(|i| self.delivered[*i]).sum()
    }

    /// A share of what is left on each stock line that has some: a quarter,
    /// half, three quarters or all of it, rounded up, by `a` and the line's
    /// place among the stock lines.
    fn asks(&self, a: u8) -> Vec<(usize, i64)> {
        self.stock()
            .into_iter()
            .enumerate()
            .filter(|(_, i)| self.remaining(*i) > 0)
            .map(|(p, i)| {
                let k = i64::try_from((usize::from(a) + p) % 4).unwrap() + 1;
                (i, (self.remaining(i) * k + 3) / 4)
            })
            .collect()
    }

    /// Base units of the item a kind sells, at the site, given 1000 received.
    fn physical(&self, kind: Kind) -> i64 {
        let held: i64 = (0..self.kinds.len())
            .filter(|i| self.kinds[*i].0 == kind)
            .map(|i| (self.delivered[i] - self.returned[i]) * kind.per())
            .sum();
        1000 - held
    }
}

/// The reason a fulfil call over `ask` is refused when `remaining` is left.
fn over_delivery_parts(reason: &str) -> (String, Decimal, Decimal) {
    let p: Vec<&str> = reason.split(':').collect();
    assert_eq!(p[0], "delivery_exceeds_invoiced", "{reason}");
    (p[1].to_string(), d(p[2]), d(p[3]))
}

/// Property 11: Fulfilment state is derived and monotonic.
///
/// For an issued invoice with stock lines, after any sequence of fulfil
/// deliveries and delivery returns the state equals the derivation from the
/// quantities delivered, gross of returns, and never moves backwards; once it
/// is FULFILLED further fulfils are refused `fulfillment_terminal` and returns
/// restock without touching the fulfilment row; a call without lines, one past
/// what is left and one with the wrong state each write nothing. For an invoice
/// with no stock lines the old behaviour holds.
///
/// Validates: Requirements 5.1, 5.2, 5.3.
pub async fn p11_case(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6, s7: &S7, sc: &P11Scenario) {
    let n = s7.next();
    let tag = format!("p11-{n}");
    let what = format!("{tag} on {sc:?}");
    let site = s6_site(reg, t, w, s6, "p11", 1000, 1000).await;
    let kinds: Vec<(Kind, i64)> = sc
        .lines
        .iter()
        .map(|(k, q)| (Kind::from_index(*k), 1 + i64::from(*q % 5)))
        .collect();
    let invoice = issued_invoice(reg, t, w, s6, &kinds, &tag).await;
    let mut model = Model::new(&kinds);
    if model.stock().is_empty() {
        p11_plain_invoice(reg, t, w, site, &invoice, sc, &what).await;
        return;
    }
    let ordered: i64 = kinds.iter().map(|(_, q)| q).sum();
    let start = fulfilment(reg, t, invoice.header).await;
    assert_eq!(start.state, "NOT_STARTED", "{what}");
    assert_eq!(start.ordered, dec(ordered), "{what}");

    let mut journals: Vec<Uuid> = Vec::new();
    let mut rank = 0usize;
    for (i, (op, a, b)) in sc.steps.iter().enumerate() {
        let step = format!("{what}: step {i} ({op}, {a}, {b})");
        let key = format!("{tag}-step-{i}");
        let before = snapshot(reg, t, site, &invoice).await;
        let row = fulfilment(reg, t, invoice.header).await;
        let terminal = model.state() == "FULFILLED";
        let first_stock = model.stock()[0];
        match op % 5 {
            // Deliver a share of what is left.
            0 if !terminal => {
                let asks = model.asks(*a);
                let mut next = model.clone();
                for (line, qty) in &asks {
                    next.delivered[*line] += qty;
                }
                let r = fulfil(
                    reg,
                    t,
                    fulfil_spec(w, &invoice, row.version, next.state(), &asks, Some(site)),
                    &key,
                )
                .await;
                let result = committed(&r, &step);
                assert_eq!(
                    result["state"],
                    next.state(),
                    "{step}: the state is derived"
                );
                assert_eq!(
                    d(result["quantity_fulfilled"].as_str().unwrap()),
                    dec(next.progress()),
                    "{step}: the quantity is derived from the gross deliveries"
                );
                assert_eq!(
                    result["row_version"].as_i64(),
                    Some(row.version + 1),
                    "{step}: one version step"
                );
                assert_eq!(result["delivery"]["source_kind"], "INVOICE", "{step}");
                assert_eq!(
                    json_uuid(&result["delivery"]["header_id"]),
                    invoice.header,
                    "{step}"
                );
                assert!(result["delivery"]["sales_order_id"].is_null(), "{step}");
                assert!(
                    result["delivery"]["delivery_ref"]
                        .as_str()
                        .unwrap()
                        .starts_with(&format!("{}-D", invoice.number)),
                    "{step}: numbered after the invoice"
                );
                let delivered_lines = result["lines"].as_array().unwrap();
                assert_eq!(delivered_lines.len(), asks.len(), "{step}: one line each");
                let mut recorded = Vec::new();
                for ((line, qty), got) in asks.iter().zip(delivered_lines) {
                    assert_eq!(
                        json_uuid(&got["document_line_id"]),
                        invoice.lines[*line],
                        "{step}: the invoice line"
                    );
                    assert!(got["sales_line_id"].is_null(), "{step}");
                    assert_eq!(d(got["qty"].as_str().unwrap()), dec(*qty), "{step}");
                    let base = qty * kinds[*line].0.per();
                    assert_eq!(
                        d(got["value"].as_str().unwrap()),
                        dec(base * UNIT_COST),
                        "{step}: left at cost"
                    );
                    recorded.push((*line, *qty, json_uuid(&got["delivery_line_id"]), 0));
                }
                let posted = journals_of(&result);
                assert_eq!(posted.len(), asks.len(), "{step}: one journal per line");
                let totals = journal_totals(reg, t, &posted).await;
                let base_total: i64 = asks
                    .iter()
                    .map(|(line, qty)| qty * kinds[*line].0.per())
                    .sum();
                assert_eq!(totals.0, dec(base_total * UNIT_COST), "{step}: debit COGS");
                assert_eq!(
                    totals.3,
                    dec(base_total * UNIT_COST),
                    "{step}: credit inventory"
                );
                journals.extend(posted);
                next.deliveries
                    .push((json_uuid(&result["delivery"]["delivery_id"]), recorded));
                model = next;
            }
            // Past what is left.
            1 if !terminal => {
                let line = model
                    .stock()
                    .into_iter()
                    .find(|i| model.remaining(*i) > 0)
                    .expect("a stock line with something left");
                let ask = model.remaining(line) + 1;
                let r = fulfil(
                    reg,
                    t,
                    fulfil_spec(
                        w,
                        &invoice,
                        row.version,
                        "FULFILLED",
                        &[(line, ask)],
                        Some(site),
                    ),
                    &key,
                )
                .await;
                let got = refusal(&r, &step);
                assert_eq!(got.0, "INSUFFICIENT_RESIDUAL", "{step}: {got:?}");
                let (ordinal, left, asked) = over_delivery_parts(&got.1);
                assert_eq!(ordinal, (line + 1).to_string(), "{step}");
                assert_eq!(left, dec(model.remaining(line)), "{step}");
                assert_eq!(asked, dec(ask), "{step}");
                assert_eq!(
                    snapshot(reg, t, site, &invoice).await,
                    before,
                    "{step}: nothing written"
                );
            }
            // Return part of a delivered line.
            2 => {
                let open: Vec<(usize, usize)> = model
                    .deliveries
                    .iter()
                    .enumerate()
                    .flat_map(|(di, (_, lines))| {
                        lines
                            .iter()
                            .enumerate()
                            .filter(|(_, (_, qty, _, returned))| qty > returned)
                            .map(move |(li, _)| (di, li))
                    })
                    .collect();
                if open.is_empty() {
                    continue;
                }
                let (di, li) = open[(usize::from(*a) * 8 + usize::from(*b)) % open.len()];
                let (delivery, lines) = model.deliveries[di].clone();
                let (line, qty, delivery_line, returned) = lines[li];
                let back = 1 + i64::from(*b) % (qty - returned);
                let r = give_back(
                    reg,
                    t,
                    return_spec(w, delivery, &[(delivery_line, back)]),
                    &key,
                )
                .await;
                let result = committed(&r, &step);
                assert_eq!(result["delivery"]["doc_kind"], "RETURN", "{step}");
                assert_eq!(result["delivery"]["source_kind"], "INVOICE", "{step}");
                assert!(result["order"].is_null(), "{step}: no order is touched");
                let value = dec(back * kinds[line].0.per() * UNIT_COST);
                assert_eq!(
                    d(result["lines"][0]["value"].as_str().unwrap()),
                    value,
                    "{step}: back at the value it left with"
                );
                let posted = journals_of(&result);
                let totals = journal_totals(reg, t, &posted).await;
                assert_eq!(totals.1, value, "{step}: credit COGS");
                assert_eq!(totals.2, value, "{step}: debit inventory");
                journals.extend(posted);
                model.returned[line] += back;
                model.deliveries[di].1[li].3 += back;
                // The fulfilment row is not touched.
                assert_eq!(
                    fulfilment(reg, t, invoice.header).await,
                    row,
                    "{step}: a return leaves the fulfilment row alone"
                );
            }
            // A call without lines.
            3 => {
                let r = fulfil(
                    reg,
                    t,
                    fulfil_spec(w, &invoice, row.version, "PARTIAL", &[], Some(site)),
                    &key,
                )
                .await;
                let reason = if terminal {
                    "fulfillment_terminal"
                } else {
                    "stock_lines_require_delivery"
                };
                assert_eq!(
                    refusal(&r, &step),
                    ("FORBIDDEN".into(), reason.into()),
                    "{step}"
                );
                assert_eq!(
                    snapshot(reg, t, site, &invoice).await,
                    before,
                    "{step}: nothing written"
                );
            }
            // The wrong state.
            4 => {
                let asks = if terminal {
                    vec![(first_stock, 1)]
                } else {
                    model.asks(*a)
                };
                let mut next = model.clone();
                for (line, qty) in &asks {
                    next.delivered[*line] += qty;
                }
                let right = next.state();
                let wrong = if right == "PARTIAL" {
                    "FULFILLED"
                } else {
                    "PARTIAL"
                };
                let r = fulfil(
                    reg,
                    t,
                    fulfil_spec(w, &invoice, row.version, wrong, &asks, Some(site)),
                    &key,
                )
                .await;
                let want = if terminal {
                    "fulfillment_terminal".to_string()
                } else {
                    format!("fulfillment_state_mismatch:{right}")
                };
                assert_eq!(refusal(&r, &step), ("FORBIDDEN".into(), want), "{step}");
                assert_eq!(
                    snapshot(reg, t, site, &invoice).await,
                    before,
                    "{step}: nothing written"
                );
            }
            // A delivery or an over-delivery asked of a fulfilled invoice.
            _ => {
                let r = fulfil(
                    reg,
                    t,
                    fulfil_spec(
                        w,
                        &invoice,
                        row.version,
                        "FULFILLED",
                        &[(first_stock, 1)],
                        Some(site),
                    ),
                    &key,
                )
                .await;
                assert_eq!(
                    refusal(&r, &step),
                    ("FORBIDDEN".into(), "fulfillment_terminal".into()),
                    "{step}: FULFILLED is terminal"
                );
                assert_eq!(
                    snapshot(reg, t, site, &invoice).await,
                    before,
                    "{step}: nothing written"
                );
            }
        }

        // After every step the row is the derivation, the state has not gone back,
        // and the stock at the site is what the deliveries and returns left.
        let now = fulfilment(reg, t, invoice.header).await;
        assert_eq!(now.state, model.state(), "{step}: the state is derived");
        assert_eq!(
            now.quantity,
            dec(model.progress()),
            "{step}: the quantity is derived"
        );
        let ranked = ["NOT_STARTED", "PARTIAL", "FULFILLED"]
            .iter()
            .position(|s| *s == now.state)
            .unwrap();
        assert!(ranked >= rank, "{step}: the state never moves backwards");
        rank = ranked;
        assert_eq!(
            physical_at(reg, t, site, w.item).await,
            dec(model.physical(Kind::Stock)),
            "{step}: widgets at the site"
        );
        assert_eq!(
            physical_at(reg, t, site, s6.item_b).await,
            dec(model.physical(Kind::Box)),
            "{step}: gadgets at the site"
        );
    }

    // What was written adds up: per line, the rows say what the model says, and
    // the ledger holds exactly the net cost that left.
    for (i, line) in invoice.lines.iter().enumerate() {
        if !kinds[i].0.is_stock() {
            continue;
        }
        let delivered = scalar(
            reg,
            t,
            &format!(
                "SELECT COALESCE(SUM(l.qty), 0) FROM sales_delivery_lines l \
                 JOIN sales_deliveries x ON x.delivery_id = l.delivery_id \
                 WHERE l.document_line_id = '{line}' AND x.doc_kind = 'DELIVERY' \
                   AND x.source_kind = 'INVOICE' AND x.header_id = '{}'",
                invoice.header
            ),
        )
        .await;
        assert_eq!(
            d(&delivered),
            dec(model.delivered[i]),
            "{what}: delivered, line {i}"
        );
        let returned = scalar(
            reg,
            t,
            &format!(
                "SELECT COALESCE(SUM(r.qty), 0) FROM sales_delivery_lines r \
                 JOIN sales_delivery_lines l ON l.delivery_line_id = r.returns_delivery_line_id \
                 WHERE l.document_line_id = '{line}'"
            ),
        )
        .await;
        assert_eq!(
            d(&returned),
            dec(model.returned[i]),
            "{what}: returned, line {i}"
        );
    }
    let net_base: i64 = (0..kinds.len())
        .filter(|i| kinds[*i].0.is_stock())
        .map(|i| (model.delivered[i] - model.returned[i]) * kinds[i].0.per())
        .sum();
    let totals = journal_totals(reg, t, &journals).await;
    assert_eq!(
        totals.0 - totals.1,
        dec(net_base * UNIT_COST),
        "{what}: net cost of goods sold"
    );
    assert_eq!(
        totals.3 - totals.2,
        dec(net_base * UNIT_COST),
        "{what}: net inventory leaving"
    );
}

/// An invoice whose lines have no stock behind them: the old fulfil, a state
/// written by the caller, is what it still is, and a call naming lines is
/// refused.
async fn p11_plain_invoice(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    site: Uuid,
    invoice: &Invoice,
    sc: &P11Scenario,
    what: &str,
) {
    let total = fulfilment(reg, t, invoice.header).await.ordered;
    for (i, (op, _, _)) in sc.steps.iter().enumerate() {
        let step = format!("{what}: step {i} (plain)");
        let key = format!("p11-plain-{}-{i}", invoice.header);
        let before = snapshot(reg, t, site, invoice).await;
        let row = fulfilment(reg, t, invoice.header).await;
        if op % 2 == 0 {
            let r = fulfil(
                reg,
                t,
                fulfil_spec(w, invoice, row.version, "PARTIAL", &[(0, 1)], Some(site)),
                &key,
            )
            .await;
            let want = if row.state == "FULFILLED" {
                "fulfillment_terminal"
            } else {
                "document_has_no_stock_lines"
            };
            assert_eq!(
                refusal(&r, &step),
                ("FORBIDDEN".into(), want.into()),
                "{step}"
            );
            assert_eq!(
                snapshot(reg, t, site, invoice).await,
                before,
                "{step}: nothing written"
            );
            continue;
        }
        let (state, quantity) = match row.state.as_str() {
            "NOT_STARTED" => ("PARTIAL", Decimal::ONE.min(total)),
            _ => ("FULFILLED", total),
        };
        let mut spec = fulfil_spec(w, invoice, row.version, state, &[], None);
        spec.quantity_fulfilled = quantity;
        let r = fulfil(reg, t, spec, &key).await;
        if row.state == "FULFILLED" {
            assert_eq!(
                refusal(&r, &step),
                ("FORBIDDEN".into(), "fulfillment_terminal".into()),
                "{step}"
            );
            assert_eq!(
                snapshot(reg, t, site, invoice).await,
                before,
                "{step}: nothing written"
            );
            continue;
        }
        let result = committed(&r, &step);
        assert_eq!(result["state"], state, "{step}");
        assert_eq!(
            d(result["quantity_fulfilled"].as_str().unwrap()),
            quantity,
            "{step}"
        );
        assert_eq!(
            result["row_version"].as_i64(),
            Some(row.version + 1),
            "{step}"
        );
        assert!(result["delivery"].is_null(), "{step}: no delivery");
        assert!(result["journals"].is_null(), "{step}: no journal");
    }
    let on_invoice = scalar(
        reg,
        t,
        &format!(
            "SELECT count(*) FROM sales_deliveries WHERE header_id = '{}'",
            invoice.header
        ),
    )
    .await;
    assert_eq!(
        on_invoice, "0",
        "{what}: no delivery for an invoice with no stock lines"
    );
}

// ---------------------------------------------------------------------------
// the command: refusals, a walk, returns, orders' invoices, locks, a race
// ---------------------------------------------------------------------------

/// Refusals leave nothing behind and say why; a walk through two deliveries
/// brings the invoice to FULFILLED with the cost posted and the delivery
/// numbered after the invoice.
///
/// Validates: Requirements 5.1, 5.2, 5.3, 5.4.
pub async fn s8_fulfil_validates_and_walks(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
) {
    let n = s7.next();
    let tag = format!("s8a-{n}");
    let site = s6_site(reg, t, w, s6, "s8a", 1000, 1000).await;
    let other = s6_site(reg, t, w, s6, "s8a-other", 1000, 1000).await;
    let tiny = s6_site(reg, t, w, s6, "s8a-tiny", 2, 2).await;
    let invoice = issued_invoice(
        reg,
        t,
        w,
        s6,
        &[(Kind::Stock, 5), (Kind::Box, 2), (Kind::Plain, 3)],
        &tag,
    )
    .await;
    let start = fulfilment(reg, t, invoice.header).await;
    assert_eq!(start.ordered, dec(10), "every line counts as ordered");
    let before = snapshot(reg, t, site, &invoice).await;

    type Edit = Box<dyn Fn(&mut dty::FulfillSpec)>;
    let location_elsewhere = default_location_of(reg, t, other).await;
    let plain_line = invoice.lines[2];
    let refusals: Vec<(&str, Edit, &str, &str)> = vec![
        (
            "no lines",
            Box::new(|s| s.lines.clear()),
            "FORBIDDEN",
            "stock_lines_require_delivery",
        ),
        (
            "no warehouse",
            Box::new(|s| s.warehouse_id = None),
            "FORBIDDEN",
            "warehouse_required",
        ),
        (
            "a warehouse of another entity",
            {
                let foreign = w.foreign_warehouse;
                Box::new(move |s| s.warehouse_id = Some(foreign))
            },
            "RESOURCE_NOT_FOUND",
            "inventory:inv_warehouses:",
        ),
        (
            "a location of another warehouse",
            Box::new(move |s| s.location_id = Some(location_elsewhere)),
            "",
            "",
        ),
        (
            "a line that is not a stock line",
            Box::new(move |s| {
                s.lines = vec![dty::FulfillLineSpec {
                    line_id: plain_line,
                    qty: dec(1),
                }]
            }),
            "RESOURCE_NOT_FOUND",
            "commercial_lines_v2:",
        ),
        (
            "a line that is not on the invoice",
            Box::new(|s| {
                s.lines = vec![dty::FulfillLineSpec {
                    line_id: Uuid::new_v4(),
                    qty: dec(1),
                }]
            }),
            "RESOURCE_NOT_FOUND",
            "commercial_lines_v2:",
        ),
        (
            "a line twice",
            Box::new(|s| {
                let again = s.lines[0].clone();
                s.lines.push(again);
            }),
            "FORBIDDEN",
            "fulfil_line_duplicated:1",
        ),
        (
            "a zero quantity",
            Box::new(|s| s.lines[0].qty = Decimal::ZERO),
            "FORBIDDEN",
            "qty_not_positive:1",
        ),
        (
            "more than was invoiced",
            Box::new(|s| s.lines[0].qty = dec(6)),
            "INSUFFICIENT_RESIDUAL",
            "delivery_exceeds_invoiced:1:",
        ),
        (
            "a fraction of a base unit",
            Box::new(|s| s.lines[0].qty = d("0.123456789")),
            "FORBIDDEN",
            "",
        ),
        (
            "a state that is not the derived one",
            Box::new(|s| s.state = dty::FulfillmentState::Fulfilled),
            "FORBIDDEN",
            "fulfillment_state_mismatch:PARTIAL",
        ),
        (
            "not started",
            Box::new(|s| s.state = dty::FulfillmentState::NotStarted),
            "FORBIDDEN",
            "fulfillment_state_mismatch:PARTIAL",
        ),
        (
            "cancelled",
            Box::new(|s| s.state = dty::FulfillmentState::Cancelled),
            "FORBIDDEN",
            "fulfillment_state_mismatch:PARTIAL",
        ),
        (
            "an old version",
            Box::new(|s| s.expected_fulfillment_version += 1),
            "VERSION_CONFLICT",
            "fulfillment:",
        ),
        (
            "a book that is not the invoice's",
            Box::new(|s| s.book_id = Some(Uuid::new_v4())),
            "",
            "",
        ),
        (
            "no delivery date",
            Box::new(|s| s.delivery_date = None),
            "FORBIDDEN",
            "delivery_date_required",
        ),
        (
            "a date outside every open period",
            Box::new(|s| s.delivery_date = Some(AccountingDate::parse("2026-09-01").unwrap())),
            "PERIOD_CLOSED",
            "",
        ),
    ];
    for (i, (what, edit, code, prefix)) in refusals.iter().enumerate() {
        let mut spec = fulfil_spec(
            w,
            &invoice,
            start.version,
            "PARTIAL",
            &[(0, 2), (1, 1)],
            Some(site),
        );
        edit(&mut spec);
        let r = fulfil(reg, t, spec, &format!("{tag}-refusal-{i}")).await;
        let got = refusal(&r, what);
        if code.is_empty() {
            assert_ne!(got.0, "", "{what}: {got:?}");
        } else {
            reason_starts(&got, code, prefix, what);
        }
        assert_eq!(
            snapshot(reg, t, site, &invoice).await,
            before,
            "{what}: nothing written"
        );
    }

    // Not enough stock at the site: the whole call is refused.
    let r = fulfil(
        reg,
        t,
        fulfil_spec(
            w,
            &invoice,
            start.version,
            "PARTIAL",
            &[(0, 3), (1, 1)],
            Some(tiny),
        ),
        &format!("{tag}-tiny"),
    )
    .await;
    reason_starts(
        &refusal(&r, "short of stock"),
        "INSUFFICIENT_RESIDUAL",
        "inventory:insufficient_available:",
        "short of stock",
    );
    assert_eq!(
        snapshot(reg, t, site, &invoice).await,
        before,
        "short of stock: nothing written"
    );

    // A data-entry principal may draft, not move stock.
    let r = docs::fulfill_document(
        reg,
        &t.clerk,
        &format!("{tag}-clerk"),
        fulfil_spec(
            w,
            &invoice,
            start.version,
            "PARTIAL",
            &[(0, 2), (1, 1)],
            Some(site),
        ),
    )
    .await;
    assert_eq!(
        refusal(&r, "a clerk"),
        ("FORBIDDEN".into(), "capability:inventory:issue".into()),
        "a clerk may not deliver stock"
    );
    assert_eq!(
        snapshot(reg, t, site, &invoice).await,
        before,
        "a clerk: nothing written"
    );

    // The first delivery: 2 widgets and 1 box of gadgets.
    let first = committed(
        &fulfil(
            reg,
            t,
            fulfil_spec(
                w,
                &invoice,
                start.version,
                "PARTIAL",
                &[(0, 2), (1, 1)],
                Some(site),
            ),
            &format!("{tag}-first"),
        )
        .await,
        "the first delivery",
    );
    assert_eq!(first["state"], "PARTIAL");
    assert_eq!(d(first["quantity_fulfilled"].as_str().unwrap()), dec(3));
    assert_eq!(
        first["delivery"]["delivery_ref"],
        format!("{}-D1", invoice.number)
    );
    assert_eq!(first["lines"].as_array().unwrap().len(), 2);
    // Widgets leave at 10, a box of twelve gadgets at 120.
    assert_eq!(first["lines"][0]["value"], "20.0000");
    assert_eq!(first["lines"][1]["value"], "120.0000");
    assert_eq!(first["lines"][1]["base_qty"], "12");
    let totals = journal_totals(reg, t, &journals_of(&first)).await;
    assert_eq!(totals.0, dec(140), "debit COGS");
    assert_eq!(totals.3, dec(140), "credit inventory");
    assert_eq!(physical_at(reg, t, site, w.item).await, dec(998));
    assert_eq!(physical_at(reg, t, site, s6.item_b).await, dec(988));
    // The delivery's source is the invoice and its stock lane document names it.
    let source = scalar(
        reg,
        t,
        &format!(
            "SELECT kind || ':' || COALESCE(header_id::text, '-') FROM inv_source_documents \
             WHERE source_document_id = '{}'",
            first["delivery"]["source_document_id"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(source, format!("SALE_ORDER:{}", invoice.header));
    let movement_of = movement(reg, t, json_uuid(&first["lines"][0]["movement_id"])).await;
    assert_eq!(movement_of.kind, "ISSUE");
    assert_eq!(movement_of.qty, dec(-2));

    // The same key replays the answer; the stock moved once.
    let again = fulfil(
        reg,
        t,
        fulfil_spec(
            w,
            &invoice,
            start.version,
            "PARTIAL",
            &[(0, 2), (1, 1)],
            Some(site),
        ),
        &format!("{tag}-first"),
    )
    .await;
    assert!(is_replay(&again), "a repeated key is a replay");
    assert_eq!(physical_at(reg, t, site, w.item).await, dec(998));

    // The second delivery finishes the invoice, from another site and a named
    // location, and the plain line did not have to be delivered.
    let version = first["row_version"].as_i64().unwrap();
    let location = default_location_of(reg, t, other).await;
    let mut finish = fulfil_spec(
        w,
        &invoice,
        version,
        "FULFILLED",
        &[(1, 1), (0, 3)],
        Some(other),
    );
    finish.location_id = Some(location);
    let second = committed(
        &fulfil(reg, t, finish, &format!("{tag}-second")).await,
        "the second delivery",
    );
    assert_eq!(second["state"], "FULFILLED");
    assert_eq!(d(second["quantity_fulfilled"].as_str().unwrap()), dec(7));
    assert_eq!(
        second["delivery"]["delivery_ref"],
        format!("{}-D2", invoice.number)
    );
    assert_eq!(
        second["lines"][0]["seq"], 1,
        "delivery lines follow the invoice's line order"
    );
    assert_eq!(
        json_uuid(&second["lines"][0]["document_line_id"]),
        invoice.lines[0],
        "widgets first, whatever order the caller named them in"
    );
    assert_eq!(json_uuid(&second["lines"][0]["location_id"]), location);
    assert_eq!(physical_at(reg, t, other, w.item).await, dec(997));
    let row = fulfilment(reg, t, invoice.header).await;
    assert_eq!(row.state, "FULFILLED");
    assert_eq!(row.quantity, dec(7));
    assert!(
        row.quantity <= row.ordered,
        "the fulfilled quantity never passes the ordered quantity"
    );
    assert_eq!(
        scalar(
            reg,
            t,
            &format!(
                "SELECT fulfilled_at IS NOT NULL FROM commercial_document_fulfillments \
                 WHERE header_id = '{}'",
                invoice.header
            )
        )
        .await,
        "true",
        "FULFILLED is stamped"
    );

    // FULFILLED is terminal.
    let before = snapshot(reg, t, site, &invoice).await;
    let r = fulfil(
        reg,
        t,
        fulfil_spec(w, &invoice, row.version, "FULFILLED", &[(0, 1)], Some(site)),
        &format!("{tag}-terminal"),
    )
    .await;
    assert_eq!(
        refusal(&r, "after FULFILLED"),
        ("FORBIDDEN".into(), "fulfillment_terminal".into())
    );
    assert_eq!(
        snapshot(reg, t, site, &invoice).await,
        before,
        "after FULFILLED: nothing written"
    );
}

/// A return of an invoice's delivery restocks the stock where it left from and
/// reverses cost of goods sold at the value it left with, leaves the fulfilment
/// row alone (also after FULFILLED), and gross deliveries do not fall: returned
/// units cannot be delivered again by the invoice.
///
/// Validates: Requirements 5.3.
pub async fn s8_returns_of_invoice_deliveries(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
) {
    let n = s7.next();
    let tag = format!("s8b-{n}");
    let site = s6_site(reg, t, w, s6, "s8b", 1000, 1000).await;
    let invoice = issued_invoice(reg, t, w, s6, &[(Kind::Stock, 5), (Kind::Box, 2)], &tag).await;
    let start = fulfilment(reg, t, invoice.header).await;
    let first = committed(
        &fulfil(
            reg,
            t,
            fulfil_spec(
                w,
                &invoice,
                start.version,
                "PARTIAL",
                &[(0, 3), (1, 1)],
                Some(site),
            ),
            &format!("{tag}-first"),
        )
        .await,
        "the first delivery",
    );
    let delivery = delivery_of(&first);
    let widgets = json_uuid(&first["lines"][0]["delivery_line_id"]);
    let boxes = json_uuid(&first["lines"][1]["delivery_line_id"]);
    let row = fulfilment(reg, t, invoice.header).await;

    // Return all of the three widgets: they come back at what they left with.
    let r = committed(
        &give_back(
            reg,
            t,
            return_spec(w, delivery, &[(widgets, 3)]),
            &format!("{tag}-ret-1"),
        )
        .await,
        "a return",
    );
    assert_eq!(r["delivery"]["doc_kind"], "RETURN");
    assert_eq!(
        r["delivery"]["delivery_ref"],
        format!("{}-R1", invoice.number)
    );
    assert_eq!(r["delivery"]["returns_delivery_id"], delivery.to_string());
    assert_eq!(r["lines"][0]["value"], "30.0000");
    assert_eq!(
        json_uuid(&r["lines"][0]["document_line_id"]),
        invoice.lines[0],
        "the return names the invoice line"
    );
    assert!(r["lines"][0]["sales_line_id"].is_null());
    assert_eq!(
        physical_at(reg, t, site, w.item).await,
        dec(1000),
        "restocked"
    );
    let totals = journal_totals(reg, t, &journals_of(&r)).await;
    assert_eq!(
        (totals.1, totals.2),
        (dec(30), dec(30)),
        "COGS reversed, inventory debited"
    );
    let mv = movement(reg, t, json_uuid(&r["lines"][0]["movement_id"])).await;
    assert_eq!(mv.kind, "RETURN_RECEIPT");
    assert_eq!(
        mv.source_movement,
        Some(json_uuid(&first["lines"][0]["movement_id"])),
        "the return names the movement that left"
    );
    assert_eq!(
        fulfilment(reg, t, invoice.header).await,
        row,
        "the fulfilment row is untouched"
    );

    // More than was delivered cannot come back; a return of a return is refused.
    let before = snapshot(reg, t, site, &invoice).await;
    let r2 = give_back(
        reg,
        t,
        return_spec(w, delivery, &[(widgets, 1)]),
        &format!("{tag}-ret-2"),
    )
    .await;
    reason_starts(
        &refusal(&r2, "past the delivered quantity"),
        "INSUFFICIENT_RESIDUAL",
        "return_exceeds_delivered:1:",
        "past the delivered quantity",
    );
    let r3 = give_back(
        reg,
        t,
        return_spec(
            w,
            json_uuid(&r["delivery"]["delivery_id"]),
            &[(json_uuid(&r["lines"][0]["delivery_line_id"]), 1)],
        ),
        &format!("{tag}-ret-3"),
    )
    .await;
    assert_eq!(
        refusal(&r3, "a return of a return"),
        ("FORBIDDEN".into(), "delivery_is_a_return".into())
    );
    assert_eq!(
        snapshot(reg, t, site, &invoice).await,
        before,
        "refusals write nothing"
    );

    // Gross deliveries do not fall: 3 of 5 widgets were delivered and returned, so
    // 2 are left for the invoice to deliver, not 5.
    let r4 = fulfil(
        reg,
        t,
        fulfil_spec(w, &invoice, row.version, "PARTIAL", &[(0, 3)], Some(site)),
        &format!("{tag}-again"),
    )
    .await;
    reason_starts(
        &refusal(&r4, "redelivering returned units"),
        "INSUFFICIENT_RESIDUAL",
        "delivery_exceeds_invoiced:1:",
        "redelivering returned units",
    );
    let rest = committed(
        &fulfil(
            reg,
            t,
            fulfil_spec(
                w,
                &invoice,
                row.version,
                "FULFILLED",
                &[(0, 2), (1, 1)],
                Some(site),
            ),
            &format!("{tag}-rest"),
        )
        .await,
        "the rest",
    );
    assert_eq!(
        rest["state"], "FULFILLED",
        "gross delivered equals invoiced, whatever came back"
    );
    assert_eq!(
        d(rest["quantity_fulfilled"].as_str().unwrap()),
        dec(7),
        "the quantity is gross: 3 + 2 widgets and 1 + 1 boxes"
    );
    let done = fulfilment(reg, t, invoice.header).await;

    // After FULFILLED a return still restocks and leaves the row alone.
    let r5 = committed(
        &give_back(
            reg,
            t,
            return_spec(w, delivery, &[(boxes, 1)]),
            &format!("{tag}-ret-5"),
        )
        .await,
        "a return after FULFILLED",
    );
    assert_eq!(
        r5["delivery"]["delivery_ref"],
        format!("{}-R2", invoice.number)
    );
    assert_eq!(r5["lines"][0]["value"], "120.0000");
    assert_eq!(fulfilment(reg, t, invoice.header).await, done);
    assert_eq!(done.state, "FULFILLED");
}

/// Lines a sales order sourced are not the invoice's to deliver: an invoice
/// drafted from an order keeps the old fulfil, a state written by the caller,
/// and a call naming lines is refused.
///
/// Validates: Requirements 5.1, 5.2.
pub async fn s8_order_sourced_lines_keep_the_old_fulfil(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
) {
    let n = s7.next();
    let tag = format!("s8c-{n}");
    let site = s6_site(reg, t, w, s6, "s8c", 1000, 1000).await;
    let order = confirmed_order(reg, t, w, s6, site, false, &[(Kind::Stock, 4)], &tag).await;
    committed(
        &deliver(
            reg,
            t,
            record_spec(w, order, site, &[(1, 4)], false),
            &format!("{tag}-deliver"),
        )
        .await,
        "the order's delivery",
    );
    let header = drafted_invoice(reg, t, order, &format!("{tag}-invoice")).await;
    committed(
        &issue_invoice(reg, t, w, header, &format!("{tag}-issue")).await,
        "issue",
    );
    let line: Uuid = scalar(
        reg,
        t,
        &format!("SELECT line_id FROM commercial_lines_v2 WHERE header_id = '{header}'"),
    )
    .await
    .parse()
    .unwrap();
    let invoice = Invoice {
        header,
        number: String::new(),
        lines: vec![line],
    };
    let before = snapshot(reg, t, site, &invoice).await;
    let row = fulfilment(reg, t, header).await;
    let r = fulfil(
        reg,
        t,
        fulfil_spec(w, &invoice, row.version, "PARTIAL", &[(0, 1)], Some(site)),
        &format!("{tag}-lines"),
    )
    .await;
    assert_eq!(
        refusal(&r, "naming an order-sourced line"),
        ("FORBIDDEN".into(), "document_has_no_stock_lines".into())
    );
    assert_eq!(
        snapshot(reg, t, site, &invoice).await,
        before,
        "nothing written"
    );

    let mut state_only = fulfil_spec(w, &invoice, row.version, "PARTIAL", &[], None);
    state_only.quantity_fulfilled = dec(1);
    let ok = committed(
        &fulfil(reg, t, state_only, &format!("{tag}-state")).await,
        "a state-only fulfil",
    );
    assert_eq!(ok["state"], "PARTIAL");
    assert_eq!(d(ok["quantity_fulfilled"].as_str().unwrap()), dec(1));
    assert!(ok["delivery"].is_null(), "the old path moves no stock");
    assert_eq!(
        scalar(
            reg,
            t,
            &format!("SELECT count(*) FROM sales_deliveries WHERE header_id = '{header}'")
        )
        .await,
        "0"
    );
}

/// A fulfil takes the invoice's fulfilment row first, then the profile, then
/// every balance in sorted order, then the journals, whatever order the lines
/// were named in.
///
/// Validates: Requirements 5.1, 10.3.
pub async fn s8_fulfil_lock_order(reg: &DbRegistry, t: &Tenant, w: &World, s6: &S6, s7: &S7) {
    let n = s7.next();
    let tag = format!("s8d-{n}");
    let site = s6_site(reg, t, w, s6, "s8d", 1000, 1000).await;
    let invoice = issued_invoice(
        reg,
        t,
        w,
        s6,
        &[(Kind::Box, 2), (Kind::Stock, 3), (Kind::Plain, 1)],
        &tag,
    )
    .await;
    let row = fulfilment(reg, t, invoice.header).await;
    let (r, events) = lock_trace::capture(fulfil(
        reg,
        t,
        fulfil_spec(
            w,
            &invoice,
            row.version,
            "PARTIAL",
            &[(1, 3), (0, 1)],
            Some(site),
        ),
        &format!("{tag}-fulfil"),
    ))
    .await;
    committed(&r, "the delivery");
    lock_trace::check_order(&events).unwrap_or_else(|e| panic!("{e}\n{events:#?}"));
    assert_eq!(
        events.first(),
        Some(&LockEvent::Header {
            table: "commercial_document_fulfillments",
            id: invoice.header,
        }),
        "the fulfilment row is the first lock\n{events:#?}"
    );
    let location = default_location_of(reg, t, site).await;
    let balances = first_balances(&events);
    let mut sorted = balances.clone();
    sorted.sort();
    assert_eq!(balances, sorted, "balances in key order\n{events:#?}");
    assert_eq!(balances.len(), 2, "one balance per stock item\n{events:#?}");
    assert!(balances.iter().all(|b| b.1 == site && b.2 == location));
    let journals = events
        .iter()
        .filter(|e| matches!(e, LockEvent::Journal))
        .count();
    assert_eq!(journals, 2, "one journal per stock line");
}

/// Two fulfil calls for the same invoice and the same quantity race: one wins,
/// the other sees the new fulfilment version, and the stock leaves once.
///
/// Validates: Requirements 5.1, 10.3.
pub async fn s8_concurrent_fulfils_deliver_once(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
) {
    let n = s7.next();
    let tag = format!("s8e-{n}");
    let site = s6_site(reg, t, w, s6, "s8e", 1000, 1000).await;
    let invoice = issued_invoice(reg, t, w, s6, &[(Kind::Stock, 5)], &tag).await;
    let row = fulfilment(reg, t, invoice.header).await;
    // The keys differ, so these are four commands, not one retried.
    let keys: Vec<String> = (0..4).map(|i| format!("{tag}-race-{i}")).collect();
    let calls: Vec<_> = keys
        .iter()
        .map(|key| {
            fulfil(
                reg,
                t,
                fulfil_spec(w, &invoice, row.version, "FULFILLED", &[(0, 5)], Some(site)),
                key,
            )
        })
        .collect();
    let results = join_all(calls).await;
    let won = results
        .iter()
        .filter(|r| matches!(receipt_of(r).0, "SUCCEEDED"))
        .count();
    assert_eq!(won, 1, "exactly one of four racing fulfils wins");
    for r in &results {
        let (state, code, reason) = receipt_of(r);
        if state != "SUCCEEDED" {
            assert!(
                matches!(
                    (code, reason),
                    (Some("VERSION_CONFLICT"), _) | (Some("FORBIDDEN"), Some("command:fulfillment_terminal"))
                ),
                "a loser sees the new version or the terminal state, not a deadlock: {state} {code:?} {reason:?}"
            );
        }
    }
    assert_eq!(
        physical_at(reg, t, site, w.item).await,
        dec(995),
        "the stock left once"
    );
    assert_eq!(fulfilment(reg, t, invoice.header).await.state, "FULFILLED");
}

// ---------------------------------------------------------------------------
// reads for the invoice page (slice S9)
// ---------------------------------------------------------------------------

fn invoice_params(entity: Uuid, header: Uuid) -> Vec<Value> {
    vec![text(&entity.to_string()), text(&header.to_string())]
}

/// The invoice page's reads report the fulfilment state and version, the
/// stock lines a fulfil call can name with what was invoiced, delivered (gross),
/// returned and is still to deliver, and the invoice's deliveries with the
/// invoice and customer in place of an order. Another entity's invoice, and an
/// invoice that is not issued, are not found.
///
/// Validates: Requirements 5.3, 10.2.
pub async fn s9_invoice_reads_report_state(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
    foreign: &S8Foreign,
) {
    let n = s7.next();
    let tag = format!("s9a-{n}");
    let site = s6_site(reg, t, w, s6, "s9a", 1000, 1000).await;
    let invoice = issued_invoice(
        reg,
        t,
        w,
        s6,
        &[(Kind::Stock, 5), (Kind::Box, 2), (Kind::Plain, 1)],
        &tag,
    )
    .await;
    let entity = w.entity;
    let header = || async {
        let rows = read(
            reg,
            t,
            "invoice_fulfilment",
            invoice_params(entity, invoice.header),
        )
        .await;
        assert_eq!(rows.len(), 1, "the invoice has one fulfilment row");
        let lines = read(
            reg,
            t,
            "invoice_fulfilment_lines",
            invoice_params(entity, invoice.header),
        )
        .await;
        (rows[0].clone(), lines)
    };

    // Nothing delivered: only the two stock lines are offered, none of the plain
    // line, and the version is the one a fulfil call must carry.
    let start = fulfilment(reg, t, invoice.header).await;
    let (row, lines) = header().await;
    assert_eq!(row["state"], "NOT_STARTED");
    assert_eq!(row["fulfillment_version"], start.version);
    assert_eq!(row["invoice_status"], "ISSUED");
    assert_eq!(row["invoice_number"], invoice.number.as_str());
    assert_eq!(row["book_id"], w.book.to_string().as_str());
    assert_eq!(lines.len(), 2, "the plain line is not delivered from stock");
    assert_eq!(lines[0]["ordinal"], 1);
    assert_eq!(lines[0]["description"], "Widget line 1");
    assert_eq!(lines[0]["item_name"], "Widget");
    assert_eq!(lines[0]["quantity"], "5");
    assert_eq!(lines[0]["delivered_qty"], "0");
    assert_eq!(lines[0]["to_deliver"], "5");
    assert_eq!(lines[1]["uom_code"], "BOX");
    assert_eq!(lines[1]["to_deliver"], "2");

    // Part delivered, then part of that taken back: delivered stays gross.
    let first = committed(
        &fulfil(
            reg,
            t,
            fulfil_spec(
                w,
                &invoice,
                start.version,
                "PARTIAL",
                &[(0, 3), (1, 1)],
                Some(site),
            ),
            &format!("{tag}-first"),
        )
        .await,
        "the first delivery",
    );
    let widgets = json_uuid(&first["lines"][0]["delivery_line_id"]);
    committed(
        &give_back(
            reg,
            t,
            return_spec(w, delivery_of(&first), &[(widgets, 2)]),
            &format!("{tag}-return"),
        )
        .await,
        "a return",
    );
    let (row, lines) = header().await;
    assert_eq!(row["state"], "PARTIAL");
    assert_eq!(row["quantity_fulfilled"], "4");
    assert_eq!(
        row["fulfillment_version"],
        fulfilment(reg, t, invoice.header).await.version
    );
    let seen: Vec<(String, String, String)> = lines
        .iter()
        .map(|l| {
            (
                l["delivered_qty"].as_str().unwrap().to_string(),
                l["returned_qty"].as_str().unwrap().to_string(),
                l["to_deliver"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            ("3".to_string(), "2".to_string(), "2".to_string()),
            ("1".to_string(), "0".to_string(), "1".to_string()),
        ],
        "gross delivered, returned apart, and what is left to deliver"
    );

    // The deliveries of the invoice, by its header: the delivery and its return,
    // named by invoice and customer, their lines named from the invoice lines.
    let deliveries = read(
        reg,
        t,
        "list_deliveries",
        vec![
            text(&entity.to_string()),
            text(&invoice.header.to_string()),
            none(),
            none(),
            none(),
            none(),
            none(),
            none(),
            limit(50),
        ],
    )
    .await;
    assert_eq!(deliveries.len(), 2, "the delivery and the return");
    for d in &deliveries {
        assert_eq!(d["header_id"], invoice.header.to_string().as_str());
        assert_eq!(d["invoice_number"], invoice.number.as_str());
        assert_eq!(d["customer_name"], "Northwind Retail");
        assert!(d["sales_order_id"].is_null() && d["order_number"].is_null());
    }
    let delivery_lines = read(
        reg,
        t,
        "list_delivery_lines",
        delivery_lines_params(entity, delivery_of(&first)),
    )
    .await;
    assert_eq!(delivery_lines[0]["description"], "Widget line 1");
    assert_eq!(delivery_lines[0]["item_name"], "Widget");
    assert_eq!(delivery_lines[0]["order_line_seq"], 1);
    assert_eq!(delivery_lines[0]["returned_qty"], "2");
    assert_eq!(delivery_lines[1]["uom_code"], "BOX");

    // Another entity's invoice, an unknown id and a draft are all not found, and
    // its deliveries are not listed under that header either.
    for id in [foreign.header, Uuid::new_v4()] {
        assert!(
            read(reg, t, "invoice_fulfilment", invoice_params(entity, id))
                .await
                .is_empty(),
            "an invoice that is not this entity's has no fulfilment"
        );
        assert!(read(
            reg,
            t,
            "invoice_fulfilment_lines",
            invoice_params(entity, id)
        )
        .await
        .is_empty());
    }
    let draft = json_uuid(
        &committed(
            &docs::draft_document(
                reg,
                &t.ctx,
                &format!("{tag}-draft-only"),
                dty::DraftSpec {
                    kind: dty::DocumentKind::Invoice,
                    party_id: s6.customer,
                    book_id: w.book,
                    series_id: None,
                    currency: "EUR".into(),
                    payment_terms_id: None,
                    due_date: None,
                    original_header_id: None,
                    independent_credit_reason: None,
                    doc_discount_percent: None,
                    doc_discount_amount: None,
                    memo: "draft".into(),
                    source_channel: "API".into(),
                    lines: vec![dty::DraftLineSpec {
                        catalog_item_id: Some(s6.cat_stock),
                        description: "Widget".into(),
                        quantity: dec(1).to_string(),
                        unit_price: price_of(0),
                        uom_code: None,
                        discount_percent: None,
                        tax_code: None,
                        tax_mode: None,
                        account_id: None,
                        dimension_set_id: None,
                        source_line_ref: None,
                        tax: Default::default(),
                    }],
                    tax: Default::default(),
                },
            )
            .await,
            "a draft",
        )["header_id"],
    );
    assert!(
        read(reg, t, "invoice_fulfilment", invoice_params(entity, draft))
            .await
            .is_empty(),
        "a draft has no fulfilment row yet"
    );
}

// ---------------------------------------------------------------------------
// Property 25, fulfil part: another entity's ids
// ---------------------------------------------------------------------------

/// An issued invoice of another entity, and one of its lines.
pub struct S8Foreign {
    header: Uuid,
    line: Uuid,
}

pub async fn s8_foreign_setup(reg: &DbRegistry, t: &Tenant, w: &World) -> S8Foreign {
    let id = Uuid::new_v4;
    let (header, line, row, cmd) = (id(), id(), id(), id());
    let other = w.foreign_entity;
    exec(
        reg,
        t,
        &format!(
            // As in the order setups: a tenant schema holds one entity profile, so
            // the other entity's rows go in with foreign keys and triggers off.
            "SET LOCAL session_replication_role = replica; \
             INSERT INTO commercial_headers_v2 (header_id, entity_id, document_kind, status, \
               temporary_ref, document_number, currency, created_command_id, created_by_kind, created_by_id) \
             VALUES ('{header}', '{other}', 'INVOICE', 'ISSUED', 'TMP-THEIRS', 'THEIRS-1', 'EUR', \
               '{cmd}', 'USER', '{cmd}'); \
             INSERT INTO commercial_lines_v2 (line_id, header_id, entity_id, ordinal, quantity, unit_price) \
             VALUES ('{line}', '{header}', '{other}', 1, 1, 1); \
             INSERT INTO commercial_document_fulfillments (fulfillment_id, entity_id, header_id, quantity_ordered) \
             VALUES ('{row}', '{other}', '{header}', 1)"
        ),
    )
    .await;
    S8Foreign { header, line }
}

/// One way to hand the fulfil command an id of another entity.
#[derive(Clone, Copy)]
enum FulfilProbe {
    Header,
    Line,
    Warehouse,
    Location,
    Book,
}

impl FulfilProbe {
    const ALL: [FulfilProbe; 5] = [
        FulfilProbe::Header,
        FulfilProbe::Line,
        FulfilProbe::Warehouse,
        FulfilProbe::Location,
        FulfilProbe::Book,
    ];

    fn name(self) -> &'static str {
        match self {
            FulfilProbe::Header => "an invoice",
            FulfilProbe::Line => "an invoice line",
            FulfilProbe::Warehouse => "a warehouse",
            FulfilProbe::Location => "a location",
            FulfilProbe::Book => "a book",
        }
    }
}

/// Property 25, fulfil part: `commercial.document.fulfill` with lines, given an
/// invoice, invoice line, warehouse, location or book of the other entity, is
/// refused exactly as for a random id, with the same words, and writes nothing.
///
/// Validates: Requirement 10.4.
#[allow(clippy::too_many_arguments)]
pub async fn p25_fulfil_case(
    reg: &DbRegistry,
    t: &Tenant,
    w: &World,
    s6: &S6,
    s7: &S7,
    foreign: &S6Foreign,
    other: &S7Foreign,
    invoice_of_other: &S8Foreign,
    random: Uuid,
) {
    let n = s7.next();
    let tag = format!("p25f-{n}");
    let site = s6_site(reg, t, w, s6, "p25f", 100, 100).await;
    let invoice = issued_invoice(reg, t, w, s6, &[(Kind::Stock, 3), (Kind::Plain, 1)], &tag).await;
    let row = fulfilment(reg, t, invoice.header).await;
    for probe in FulfilProbe::ALL {
        let what = probe.name();
        let foreign_id = match probe {
            FulfilProbe::Header => invoice_of_other.header,
            FulfilProbe::Line => invoice_of_other.line,
            FulfilProbe::Warehouse => w.foreign_warehouse,
            FulfilProbe::Location => other.location,
            FulfilProbe::Book => foreign.book,
        };
        let run = |id: Uuid, key: String| {
            let invoice = &invoice;
            async move {
                let mut spec =
                    fulfil_spec(w, invoice, row.version, "PARTIAL", &[(0, 1)], Some(site));
                match probe {
                    FulfilProbe::Header => spec.header_id = id,
                    FulfilProbe::Line => spec.lines[0].line_id = id,
                    FulfilProbe::Warehouse => spec.warehouse_id = Some(id),
                    FulfilProbe::Location => spec.location_id = Some(id),
                    FulfilProbe::Book => spec.book_id = Some(id),
                }
                fulfil(reg, t, spec, &key).await
            }
        };
        let before = snapshot(reg, t, site, &invoice).await;
        let unknown = run(random, format!("{tag}-{what}-u")).await;
        let found = run(foreign_id, format!("{tag}-{what}-f")).await;
        assert_eq!(
            snapshot(reg, t, site, &invoice).await,
            before,
            "{what}: nothing written"
        );
        let (uc, ur) = refusal(&unknown, &format!("{what}: an unknown id"));
        let (fc, fr) = refusal(&found, &format!("{what}: another entity's id"));
        assert_eq!(uc, "RESOURCE_NOT_FOUND", "{what}: {ur}");
        assert_eq!(fc, uc, "{what}: the same refusal code");
        assert_eq!(
            fr.replace(&foreign_id.to_string(), "ID"),
            ur.replace(&random.to_string(), "ID"),
            "{what}: the same wording, so no existence oracle across entities"
        );
    }
    // The other entity's invoice is untouched.
    assert_eq!(
        scalar(
            reg,
            t,
            &format!(
                "SELECT state FROM commercial_document_fulfillments WHERE header_id = '{}'",
                invoice_of_other.header
            )
        )
        .await,
        "NOT_STARTED"
    );
}
