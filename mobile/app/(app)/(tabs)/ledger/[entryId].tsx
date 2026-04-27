import { useEffect, useState } from 'react';
import { useLocalSearchParams } from 'expo-router';
import { ScrollView, StyleSheet, Text, View } from 'react-native';
import { graphqlRequest } from '@/lib/graphql/client';

type LedgerLine = {
  id: string;
  accountCode: string;
  accountName: string;
  debit: string;
  credit: string;
};

type JournalEntryDetail = {
  id: string;
  entryDate: string;
  description: string;
  status: string;
  reference?: string | null;
  totalAmount: string;
  currency: string;
};

const ENTRY_DETAIL_QUERY = `
  query MobileLedgerDetailQuery($id: ID!) {
    node(id: $id) {
      ... on JournalEntry {
        id
        entryDate
        description
        status
        reference
        totalAmount
        currency
      }
    }
  }
`;

const ENTRY_LINES_QUERY = `
  query MobileLedgerLinesQuery($entryId: String!, $first: Int) {
    journalLines(entryId: $entryId, first: $first) {
      edges {
        node {
          id
          accountCode
          accountName
          debit
          credit
        }
      }
    }
  }
`;

export default function LedgerEntryDetailScreen() {
  const { entryId } = useLocalSearchParams<{ entryId: string }>();
  const [entry, setEntry] = useState<JournalEntryDetail | null>(null);
  const [lines, setLines] = useState<LedgerLine[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    async function loadDetail() {
      if (!entryId) return;
      setLoading(true);
      setError(null);
      try {
        const entryData = await graphqlRequest<{ node: JournalEntryDetail | null }>(ENTRY_DETAIL_QUERY, { id: entryId });
        const linesData = await graphqlRequest<{ journalLines: { edges: Array<{ node: LedgerLine }> } }>(
          ENTRY_LINES_QUERY,
          { entryId, first: 50 },
        );
        setEntry(entryData.node);
        setLines(linesData.journalLines.edges.map((edge) => edge.node));
      } catch (err) {
        setError(err instanceof Error ? err.message : 'Failed to load entry detail');
      } finally {
        setLoading(false);
      }
    }

    loadDetail();
  }, [entryId]);

  if (loading) return <Text style={styles.info}>Loading entry detail…</Text>;
  if (error) return <Text style={styles.error}>{error}</Text>;
  if (!entry) return <Text style={styles.info}>Entry not found.</Text>;

  return (
    <ScrollView style={styles.container} contentContainerStyle={styles.content}>
      <View style={styles.card}>
        <Text style={styles.heading}>{entry.description}</Text>
        <Text style={styles.meta}>{entry.entryDate} · {entry.status}</Text>
        <Text style={styles.meta}>Reference: {entry.reference ?? '—'}</Text>
        <Text style={styles.amount}>{entry.totalAmount} {entry.currency}</Text>
      </View>

      <View style={styles.card}>
        <Text style={styles.heading}>Journal lines</Text>
        {lines.map((line) => (
          <View key={line.id} style={styles.row}>
            <Text style={styles.account}>{line.accountCode} · {line.accountName}</Text>
            <Text style={styles.meta}>Dr {line.debit} | Cr {line.credit}</Text>
          </View>
        ))}
        {lines.length === 0 ? <Text style={styles.meta}>No lines available.</Text> : null}
      </View>
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  container: { flex: 1, backgroundColor: '#f8fafc' },
  content: { padding: 16, gap: 12 },
  card: { backgroundColor: '#fff', borderRadius: 10, padding: 12 },
  heading: { fontSize: 15, fontWeight: '700', color: '#0f172a', marginBottom: 4 },
  meta: { fontSize: 12, color: '#64748b' },
  amount: { marginTop: 8, fontSize: 14, fontWeight: '600', color: '#1e293b' },
  row: { borderTopWidth: 1, borderTopColor: '#f1f5f9', paddingTop: 8, marginTop: 8 },
  account: { fontSize: 13, color: '#1e293b', fontWeight: '500' },
  info: { padding: 16, color: '#64748b' },
  error: { padding: 16, color: '#dc2626' },
});
