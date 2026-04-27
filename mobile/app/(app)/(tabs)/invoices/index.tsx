import { useCallback, useEffect, useState } from 'react';
import { Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import { router } from 'expo-router';
import { getActiveEntityId, graphqlRequest } from '@/lib/graphql/client';

type InvoiceSummary = {
  id: string;
  invoiceNumber: string;
  counterparty: string;
  dueDate: string;
  total: string;
  currency: string;
  status: string;
};

const INVOICE_LIST_QUERY = `
  query MobileInvoiceListQuery($entityId: String!, $first: Int) {
    invoices(entityId: $entityId, first: $first) {
      edges {
        node {
          id
          invoiceNumber
          counterparty
          dueDate
          total
          currency
          status
        }
      }
    }
  }
`;

export default function InvoicesScreen() {
  const [invoices, setInvoices] = useState<InvoiceSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const entityId = await getActiveEntityId();
      if (!entityId) throw new Error('Select an entity on web first.');
      const data = await graphqlRequest<{ invoices: { edges: Array<{ node: InvoiceSummary }> } }>(INVOICE_LIST_QUERY, {
        entityId,
        first: 30,
      });
      setInvoices(data.invoices.edges.map((edge) => edge.node));
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to load invoices');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  return (
    <View style={styles.container}>
      {loading ? <Text style={styles.info}>Loading invoices…</Text> : null}
      {error ? <Text style={styles.error}>{error}</Text> : null}
      {!loading && !error && invoices.length === 0 ? <Text style={styles.info}>No invoices found.</Text> : null}

      <ScrollView contentContainerStyle={styles.list}>
        {invoices.map((invoice) => (
          <Pressable
            key={invoice.id}
            style={styles.card}
            onPress={() => router.push({ pathname: '/(app)/(tabs)/invoices/[invoiceId]', params: { invoiceId: invoice.id } })}
          >
            <Text style={styles.title}>{invoice.invoiceNumber}</Text>
            <Text style={styles.meta}>{invoice.counterparty}</Text>
            <Text style={styles.meta}>Due {invoice.dueDate} · {invoice.status}</Text>
            <Text style={styles.amount}>{invoice.total} {invoice.currency}</Text>
          </Pressable>
        ))}
      </ScrollView>
    </View>
  );
}

const styles = StyleSheet.create({
  container: { flex: 1, backgroundColor: '#f8fafc', padding: 16 },
  list: { gap: 10, paddingBottom: 20 },
  card: { backgroundColor: '#fff', borderRadius: 10, padding: 12 },
  title: { fontSize: 14, fontWeight: '700', color: '#0f172a' },
  meta: { fontSize: 12, color: '#64748b', marginTop: 2 },
  amount: { marginTop: 8, fontSize: 13, color: '#1e293b', fontWeight: '600' },
  info: { color: '#64748b', marginBottom: 10 },
  error: { color: '#dc2626', marginBottom: 10 },
});
