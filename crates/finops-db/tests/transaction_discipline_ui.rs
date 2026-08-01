#[test]
fn tenant_repositories_require_transaction_scoped_handles() {
    let tests = trybuild::TestCases::new();
    tests.compile_fail("tests/ui/transaction_discipline/fail/*.rs");
    tests.pass("tests/ui/transaction_discipline/pass/*.rs");
}
