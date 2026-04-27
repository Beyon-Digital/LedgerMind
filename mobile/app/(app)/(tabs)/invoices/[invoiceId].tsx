import { useEffect, useState } from 'react';
import { useLocalSearchParams } from 'expo-router';
import { ScrollView, StyleSheet, Text, View } from 'react-native';
import { graphqlRequest } from '@/lib/graphql/client';

type InvoiceDetail = {
  id: string;
  invoiceNumber: string;
  counterparty: string;
  issueDate: string;
  dueDate: string;
  subtotal: string;
  taxAmount: string;
  total: string;
  paidAmount: string;
  currency: string;
  status: string;
  notes?: string | null;
};

const INVOICE_DETAIL_QUERY = `
  query MobileInvoiceDetailQuery($id: ID!) {
    node(id: $id) {
      ... on Invoice {
        id
        invoiceNumber
        counterparty
        issueDate
        dueDate
        subtotal
        taxAmount
        total
        paidAmount
        currency
        status
        notes
      }
    }
  }
`;

export default function InvoiceDetailScreen() {
  const { invoiceId } = useLocalSearchParams<{ invoiceId: string }>();
  const [invoice, setInvoice] = useState<InvoiceDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    async function load() {
      if (!invoiceId) return;
      setLoading(true);
      setError(null);
      try {
        const data = await graphqlRequest<{ node: InvoiceDetail | null }>(INVOICE_DETAIL_QUERY, { id: invoiceId });
        setInvoice(data.node);
      } catch (err) {
        setError(err instanceof Error ? err.message : 'Failed to load invoice detail');
      } finally {
        setLoading(false);
      }
    }

    load();
  }, [invoiceId]);

  if (loading) return <Text style={styles.info}>Loading invoice detail…</Text>;
  if (error) return <Text style={styles.error}>{error}</Text>;
  if (!invoice) return <Text style={styles.info}>Invoice not found.</Text>;

  return (
    <ScrollView style={styles.container} contentContainerStyle={styles.content}>
      <View style={styles.card}>
        <Text style={styles.title}>{invoice.invoiceNumber}</Text>
        <Text style={styles.meta}>{invoice.counterparty}</Text>
        <Text style={styles.meta}>Issue {invoice.issueDate} · Due {invoice.dueDate}</Text>
        <Text style={styles.meta}>Status: {invoice.status}</Text>
      </View>

      <View style={styles.card}>
        <Text style={styles.row}>Subtotal: {invoice.subtotal} {invoice.currency}</Text>
        <Text style={styles.row}>Tax: {invoice.taxAmount} {invoice.currency}</Text>
        <Text style={styles.row}>Total: {invoice.total} {invoice.currency}</Text>
        <Text style={styles.row}>Paid: {invoice.paidAmount} {invoice.currency}</Text>
      </View>

      <View style={styles.card}>
        <Text style={styles.notesTitle}>Notes</Text>
        <Text style={styles.meta}>{invoice.notes?.trim() ? invoice.notes : 'No notes provided.'}</Text>
      </View>
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  container: { flex: 1, backgroundColor: '#f8fafc' },
  content: { padding: 16, gap: 12 },
  card: { backgroundColor: '#fff', borderRadius: 10, padding: 12 },
  title: { fontSize: 15, fontWeight: '700', color: '#0f172a', marginBottom: 4 },
  meta: { fontSize: 12, color: '#64748b', marginTop: 2 },
  row: { fontSize: 13, color: '#1e293b', marginBottom: 6 },
  notesTitle: { fontSize: 13, fontWeight: '600', color: '#1e293b', marginBottom: 4 },
  info: { padding: 16, color: '#64748b' },
  error: { padding: 16, color: '#dc2626' },
});
