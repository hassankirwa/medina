-- Packing four eyes (G4), review fix: an override reason is honoured only from someone who may
-- override at the order's site: an active member of the order's organization holding
-- `sales.order.approve_exception` (head of branch; super admin) with that site granted.
-- Before, any row with an override reason skipped the picker check in the database.
CREATE OR REPLACE FUNCTION guard_sales_order_pack() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.outcome = 'packed' AND NEW.override_reason IS NOT NULL AND NOT EXISTS (
        SELECT 1
        FROM sales_orders o
        JOIN memberships m ON m.organization_id = o.organization_id
                          AND m.user_id = NEW.packed_by AND m.status = 'active'
        JOIN membership_roles mr ON mr.membership_id = m.id
        JOIN role_permissions rp ON rp.role_code = mr.role_code
                                AND rp.permission_code = 'sales.order.approve_exception'
        WHERE o.id = NEW.order_id
          AND (m.all_branches OR EXISTS (
              SELECT 1 FROM branch_grants g
              WHERE g.membership_id = m.id AND g.branch_id = o.site_id))) THEN
        RAISE EXCEPTION 'only a head of branch overrides the packing check'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'sales_order_packs_override';
    END IF;
    IF NEW.outcome = 'packed' AND NEW.override_reason IS NULL AND EXISTS (
        SELECT 1 FROM pick_list_lines pl
        WHERE pl.order_id = NEW.order_id AND pl.picked_by = NEW.packed_by
          AND pl.picked_quantity > 0
          AND pl.picked_at > COALESCE(
              (SELECT max(p.packed_at) FROM sales_order_packs p
               WHERE p.order_id = NEW.order_id AND p.outcome = 'packed'), '-infinity')) THEN
        RAISE EXCEPTION 'packing is checked by someone other than the picker'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'sales_order_packs_four_eyes';
    END IF;
    RETURN NEW;
END $$;
