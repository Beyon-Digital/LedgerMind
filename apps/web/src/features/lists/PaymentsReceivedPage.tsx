//! Sales → Payments received.

import { Plus } from "@finops/ui/icons";
import { buttonVariants } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { Link, navigate } from "../../lib/router";
import { PaymentsList } from "./PaymentsList";

const RECEIVE = "/app/money/receipts/new";

export function PaymentsReceivedPage(): React.JSX.Element {
  return (
    <PaymentsList
      direction="RECEIVED"
      title="Payments received"
      actions={
        <HeaderAction
          icon={Plus}
          label="Receive payment"
          primary
          onClick={() => navigate(RECEIVE)}
        />
      }
      emptyMessage="No payments received yet."
      emptyAction={
        <Link
          href={RECEIVE}
          data-slot="button"
          className={buttonVariants({ variant: "secondary" })}
        >
          Receive payment
        </Link>
      }
    />
  );
}
