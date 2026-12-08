//! Purchases → Payments made.

import { Plus } from "@finops/ui/icons";
import { buttonVariants } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { Link, navigate } from "../../lib/router";
import { PaymentsList } from "./PaymentsList";

const PAY = "/app/money/payments";

export function PaymentsMadePage(): React.JSX.Element {
  return (
    <PaymentsList
      direction="MADE"
      title="Payments made"
      actions={<HeaderAction icon={Plus} label="Pay bills" primary onClick={() => navigate(PAY)} />}
      emptyMessage="No payments made yet."
      emptyAction={
        <Link href={PAY} data-slot="button" className={buttonVariants({ variant: "secondary" })}>
          Pay bills
        </Link>
      }
    />
  );
}
