from __future__ import annotations

from datetime import UTC, date, datetime
from decimal import Decimal
from uuid import uuid4

from sqlalchemy import func, select

from domain.invoicing.aggregates import InvoiceAggregate
from infrastructure.database.models.invoice_models import InvoiceModel


class InvoiceService:
    def __init__(self, db) -> None:
        self._db = db

    async def list_invoices(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(select(InvoiceModel).where(InvoiceModel.org_id == org_id, InvoiceModel.entity_id == entity_id).order_by(InvoiceModel.created_at.desc()))).scalars().all()
            return [self._serialize(row) for row in rows]

    async def create_invoice(self, *, org_id: str, entity_id: str, counterparty: str, issue_date: date, due_date: date, line_items: list[dict], currency: str = 'USD', notes: str | None = None) -> dict:
        subtotal = Decimal('0')
        tax_amount = Decimal('0')
        normalized_items = []
        for line in line_items:
            quantity = Decimal(str(line.get('quantity', 0)))
            unit_price = Decimal(str(line.get('unit_price', 0)))
            tax_rate = Decimal(str(line.get('tax_rate', 0)))
            line_total = quantity * unit_price
            line_tax = line_total * tax_rate
            subtotal += line_total
            tax_amount += line_tax
            normalized_items.append({
                'description': line.get('description', ''),
                'quantity': float(quantity),
                'unit_price': str(unit_price.quantize(Decimal('0.01'))),
                'tax_rate': str(tax_rate),
                'total': str((line_total + line_tax).quantize(Decimal('0.01'))),
            })
        async with self._db.session() as session:
            count = (await session.execute(select(func.count()).select_from(InvoiceModel).where(InvoiceModel.org_id == org_id, InvoiceModel.entity_id == entity_id))).scalar_one()
            invoice = InvoiceModel(
                id=str(uuid4()),
                org_id=org_id,
                entity_id=entity_id,
                invoice_number=f'INV-{count + 1:04d}',
                counterparty=counterparty,
                issue_date=issue_date,
                due_date=due_date,
                line_items=normalized_items,
                subtotal=subtotal.quantize(Decimal('0.01')),
                tax_amount=tax_amount.quantize(Decimal('0.01')),
                total=(subtotal + tax_amount).quantize(Decimal('0.01')),
                paid_amount=Decimal('0.00'),
                currency=currency,
                status='DRAFT',
                notes=notes,
            )
            session.add(invoice)
            await session.commit()
            await session.refresh(invoice)
            return self._serialize(invoice)

    async def send_invoice(self, org_id: str, invoice_id: str) -> dict:
        async with self._db.session() as session:
            invoice = (await session.execute(select(InvoiceModel).where(InvoiceModel.id == invoice_id, InvoiceModel.org_id == org_id))).scalar_one_or_none()
            if invoice is None:
                raise ValueError('Invoice not found')
            aggregate = InvoiceAggregate(status=invoice.status)
            aggregate.send()
            invoice.status = aggregate.status
            invoice.updated_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(invoice)
            return self._serialize(invoice)

    async def record_payment(self, org_id: str, invoice_id: str, amount: Decimal) -> dict:
        async with self._db.session() as session:
            invoice = (await session.execute(select(InvoiceModel).where(InvoiceModel.id == invoice_id, InvoiceModel.org_id == org_id))).scalar_one_or_none()
            if invoice is None:
                raise ValueError('Invoice not found')
            aggregate = InvoiceAggregate(status=invoice.status)
            outstanding = Decimal(str(invoice.total)) - Decimal(str(invoice.paid_amount or 0))
            if amount <= 0:
                raise ValueError('Payment amount must be positive')
            if amount > outstanding:
                amount = outstanding
            fully_paid = amount >= outstanding
            aggregate.record_payment(fully_paid=fully_paid)
            invoice.status = aggregate.status
            invoice.paid_amount = (Decimal(str(invoice.paid_amount or 0)) + amount).quantize(Decimal('0.01'))
            invoice.updated_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(invoice)
            return self._serialize(invoice)

    async def write_off(self, org_id: str, invoice_id: str) -> dict:
        async with self._db.session() as session:
            invoice = (await session.execute(select(InvoiceModel).where(InvoiceModel.id == invoice_id, InvoiceModel.org_id == org_id))).scalar_one_or_none()
            if invoice is None:
                raise ValueError('Invoice not found')
            aggregate = InvoiceAggregate(status=invoice.status)
            aggregate.write_off()
            invoice.status = aggregate.status
            invoice.updated_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(invoice)
            return self._serialize(invoice)

    async def aging_summary(self, org_id: str, entity_id: str) -> dict:
        today = date.today()
        buckets = {'current': Decimal('0'), '1_30': Decimal('0'), '31_60': Decimal('0'), '61_plus': Decimal('0')}
        async with self._db.session() as session:
            rows = (await session.execute(select(InvoiceModel).where(InvoiceModel.org_id == org_id, InvoiceModel.entity_id == entity_id))).scalars().all()
            for row in rows:
                outstanding = Decimal(str(row.total)) - Decimal(str(row.paid_amount or 0))
                if outstanding <= 0 or row.status in {'PAID', 'WRITTEN_OFF'}:
                    continue
                days_past_due = max((today - row.due_date).days, 0)
                if days_past_due == 0:
                    buckets['current'] += outstanding
                elif days_past_due <= 30:
                    buckets['1_30'] += outstanding
                elif days_past_due <= 60:
                    buckets['31_60'] += outstanding
                else:
                    buckets['61_plus'] += outstanding
        return {bucket: f'{amount.quantize(Decimal("0.01"))}' for bucket, amount in buckets.items()}

    def _serialize(self, invoice: InvoiceModel) -> dict:
        return {
            'id': invoice.id,
            'invoiceNumber': invoice.invoice_number,
            'counterparty': invoice.counterparty,
            'issueDate': invoice.issue_date.isoformat(),
            'dueDate': invoice.due_date.isoformat(),
            'lineItems': [
                {
                    'description': item['description'],
                    'quantity': item['quantity'],
                    'unitPrice': {'amount': item['unit_price'], 'currency': invoice.currency},
                    'taxRate': item['tax_rate'],
                    'total': {'amount': item['total'], 'currency': invoice.currency},
                }
                for item in (invoice.line_items or [])
            ],
            'subtotal': {'amount': f'{Decimal(str(invoice.subtotal or 0)):.2f}', 'currency': invoice.currency},
            'taxAmount': {'amount': f'{Decimal(str(invoice.tax_amount or 0)):.2f}', 'currency': invoice.currency},
            'total': {'amount': f'{Decimal(str(invoice.total or 0)):.2f}', 'currency': invoice.currency},
            'paidAmount': {'amount': f'{Decimal(str(invoice.paid_amount or 0)):.2f}', 'currency': invoice.currency},
            'status': invoice.status,
            'entityId': invoice.entity_id,
            'notes': invoice.notes,
        }
