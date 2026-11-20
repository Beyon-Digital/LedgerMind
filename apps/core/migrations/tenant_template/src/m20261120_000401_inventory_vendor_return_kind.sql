-- Inventory and order turnaround, slice S4 (M2): the VENDOR_RETURN movement kind.
--
-- Goods sent back to a vendor leave stock through a movement of their own, so
-- turnaround never counts them as cost of goods sold. `inv_stock_movements.kind`
-- is an inline CHECK of the seven original kinds; it is found by its definition,
-- dropped and re-added under a name with the original seven plus `VENDOR_RETURN`.
-- The change is additive: every existing row satisfies the wider check and no
-- row is touched.
--
-- Idempotent: the block drops whatever check on `kind` mentions `RETURN_ISSUE`
-- and adds the named constraint again, so a second run ends in the same state.

DO $$
DECLARE
    c record;
BEGIN
    IF EXISTS (SELECT 1 FROM pg_class WHERE relname = 'inv_stock_movements'
               AND relnamespace = current_schema()::regnamespace) THEN
        FOR c IN
            SELECT con.conname AS name
            FROM pg_constraint con
            JOIN pg_class rel ON rel.oid = con.conrelid
            JOIN pg_namespace nsp ON nsp.oid = rel.relnamespace
            WHERE rel.relname = 'inv_stock_movements'
              AND nsp.nspname = current_schema()
              AND con.contype = 'c'
              AND pg_get_constraintdef(con.oid) ILIKE '%RETURN_ISSUE%'
        LOOP
            EXECUTE format('ALTER TABLE inv_stock_movements DROP CONSTRAINT %I', c.name);
        END LOOP;
        ALTER TABLE inv_stock_movements
            ADD CONSTRAINT inv_stock_movements_kind_check
            CHECK (kind IN ('RECEIPT', 'RETURN_RECEIPT', 'ISSUE', 'RETURN_ISSUE',
                            'TRANSFER_OUT', 'TRANSFER_IN', 'ADJUST', 'VENDOR_RETURN'));
    END IF;
END $$;
