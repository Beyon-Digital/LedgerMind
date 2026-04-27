import { useCallback, useEffect, useState } from 'react';
import { Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import { router } from 'expo-router';
import { getActiveEntityId, graphqlRequest } from '@/lib/graphql/client';

type JournalEntrySummary = {
  id: string;
  entryDate: string;
  description: string;
  status: string;
  totalAmount: string;
  currency: string;
};

const JOURNAL_ENTRIES_QUERY = `
  query MobileLedgerListQuery($entityId: String!, $first: Int) {
    journalEntries(entityId: $entityId, first: $first) {
      edges {
        node {
          id
          entryDate
          description
          status
          totalAmount
          currency
        }
      }
    }
  }
`;

export default function LedgerScreen() {
  const [entries, setEntries] = useState<JournalEntrySummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const entityId = await getActiveEntityId();
      if (!entityId) throw new Error('Select an entity on web first.');
      const data = await graphqlRequest<{ journalEntries: { edges: Array<{ node: JournalEntrySummary }> } }>(
        JOURNAL_ENTRIES_QUERY,
        { entityId, first: 30 },
      );
      setEntries(data.journalEntries.edges.map((edge) => edge.node));
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to load ledger entries');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  return (
    <View style={styles.container}>
      {loading ? <Text style={styles.info}>Loading ledger entries…</Text> : null}
      {error ? <Text style={styles.error}>{error}</Text> : null}
      {!loading && !error && entries.length === 0 ? <Text style={styles.info}>No journal entries found.</Text> : null}

      <ScrollView contentContainerStyle={styles.list}>
        {entries.map((entry) => (
          <Pressable
            key={entry.id}
            style={styles.card}
            onPress={() => router.push({ pathname: '/(app)/(tabs)/ledger/[entryId]', params: { entryId: entry.id } })}
          >
            <Text style={styles.title}>{entry.description}</Text>
            <Text style={styles.meta}>{entry.entryDate} · {entry.status}</Text>
            <Text style={styles.amount}>{entry.totalAmount} {entry.currency}</Text>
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
  title: { fontSize: 14, fontWeight: '600', color: '#0f172a' },
  meta: { fontSize: 12, color: '#64748b', marginTop: 2 },
  amount: { fontSize: 13, color: '#1e293b', marginTop: 8, fontWeight: '500' },
  info: { color: '#64748b', marginBottom: 10 },
  error: { color: '#dc2626', marginBottom: 10 },
});
