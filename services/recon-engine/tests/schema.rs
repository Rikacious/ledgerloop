//! The schema's constraints are the last line of defence behind the parsers: these tests
//! check that Postgres itself rejects data that would corrupt reconciliation.

use sqlx::PgPool;

async fn new_import(pool: &PgPool, kind: &str, account: Option<&str>) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO imports (kind, file_name, file_sha256, account_ref)
         VALUES ($1, 'test.csv', sha256(random()::text::bytea), $2)
         RETURNING id",
    )
    .bind(kind)
    .bind(account)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Returns the name of the constraint a failed statement violated.
fn violated(err: sqlx::Error) -> String {
    err.as_database_error()
        .and_then(|e| e.constraint())
        .expect("expected a constraint violation")
        .to_owned()
}

#[sqlx::test]
async fn same_file_twice_violates_the_file_hash_key(pool: PgPool) {
    let insert = "INSERT INTO imports (kind, file_name, file_sha256)
                  VALUES ('orders', 'a.csv', sha256('same bytes'))";
    sqlx::query(insert).execute(&pool).await.unwrap();
    let err = sqlx::query(insert).execute(&pool).await.unwrap_err();
    assert_eq!(violated(err), "imports_kind_file_sha256_key");
}

#[sqlx::test]
async fn bank_imports_need_an_account(pool: PgPool) {
    let err = sqlx::query(
        "INSERT INTO imports (kind, file_name, file_sha256) VALUES ('bank', 'b.csv', sha256('x'))",
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(violated(err), "imports_account_ref_only_for_bank");
}

#[sqlx::test]
async fn settlement_net_must_equal_gross_minus_fee_minus_gst(pool: PgPool) {
    let import_id = new_import(&pool, "settlements", None).await;
    let insert = |net: i64| {
        sqlx::query(
            "INSERT INTO settlement_lines (txn_id, txn_type, payment_id, order_ref, settlement_id,
                 settled_on, txn_at, method, gross_paise, fee_paise, gst_paise, net_paise, import_id)
             VALUES ('pay_1', 'payment', 'pay_1', 'ORD-1', 'setl_1', '2026-11-04',
                 '2026-11-02T08:35:11Z', 'card', 149900, 2998, 540, $1, $2)",
        )
        .bind(net)
        .bind(import_id)
    };
    let err = insert(146_363).execute(&pool).await.unwrap_err();
    assert_eq!(violated(err), "settlement_lines_net_arithmetic");
    insert(146_362).execute(&pool).await.unwrap();
}

#[sqlx::test]
async fn bank_row_must_have_exactly_one_side(pool: PgPool) {
    let import_id = new_import(&pool, "bank", Some("ACC-1")).await;
    let err = sqlx::query(
        "INSERT INTO bank_transactions (account_ref, row_fingerprint, txn_date, value_date,
             narration, debit_paise, credit_paise, balance_paise, import_id)
         VALUES ('ACC-1', sha256('r'), '2026-11-03', '2026-11-03', 'x', 100, 100, 0, $1)",
    )
    .bind(import_id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(violated(err), "bank_transactions_one_side");
}

#[sqlx::test]
async fn refunds_cannot_exceed_the_order(pool: PgPool) {
    let import_id = new_import(&pool, "orders", None).await;
    let err = sqlx::query(
        "INSERT INTO orders (order_id, created_at, business_date, customer_ref, amount_paise,
             payment_method, payment_id, status, refunded_paise, import_id)
         VALUES ('ORD-1', now(), current_date, 'C', 1000, 'upi', 'pay_1', 'refunded', 1001, $1)",
    )
    .bind(import_id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(violated(err), "orders_refund_within_amount");
}
