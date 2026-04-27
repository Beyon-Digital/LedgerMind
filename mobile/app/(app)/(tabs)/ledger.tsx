import { Suspense, useState } from 'react';
import { View, Text, StyleSheet, Pressable } from 'react-native';
import * as SecureStore from 'expo-secure-store';

const API_URL = process.env.EXPO_PUBLIC_API_URL ?? 'http://localhost:8000';

const CREATE_JOURNAL_ENTRY_MUTATION = `
  mutation RelayCreateJournalEntryFlowMutation($input: CreateJournalEntryInput!) {
    createJournalEntry(input: $input) {
      id
      status
      description
    }
  }
`;

export default function LedgerScreen() {
  const [status, setStatus] = useState<string | null>(null);

  async function createDemoEntry() {
    const token = await SecureStore.getItemAsync('access_token');
    const entityId = await SecureStore.getItemAsync('active_entity_id');
    if (!entityId) {
      setStatus('Select an entity on web first.');
      return;
    }

    const today = new Date().toISOString().slice(0, 10);
    const response = await fetch(`${API_URL}/api/graphql`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        ...(token ? { Authorization: `Bearer ${token}` } : {}),
      },
      body: JSON.stringify({
        query: CREATE_JOURNAL_ENTRY_MUTATION,
        variables: {
          input: {
            entityId,
            entryDate: today,
            description: 'Mobile quick journal entry',
            currency: 'USD',
            reference: `mobile-${Date.now()}`,
            lines: [
              { accountCode: '1000', debit: '100.00', credit: '0.00' },
              { accountCode: '2000', debit: '0.00', credit: '100.00' },
            ],
          },
        },
      }),
    });

    const payload = await response.json();
    if (!response.ok || payload.errors?.length) {
      setStatus(payload.errors?.[0]?.message ?? 'Create journal entry mutation failed');
      return;
    }
    const entry = payload.data?.createJournalEntry;
    setStatus(`Entry ${entry?.id} created (${entry?.status})`);
  }

  return (
    <Suspense fallback={<Text style={styles.loading}>Loading…</Text>}>
      <View style={styles.container}>
        <Text style={styles.title}>Chart of Accounts</Text>
        <Text style={styles.body}>Create and post accounting entries from mobile workflows.</Text>
        <Pressable style={styles.button} onPress={createDemoEntry}>
          <Text style={styles.buttonText}>Create demo journal entry</Text>
        </Pressable>
        {status ? <Text style={styles.status}>{status}</Text> : null}
      </View>
    </Suspense>
  );
}

const styles = StyleSheet.create({
  container: { flex: 1, padding: 16, backgroundColor: '#f8fafc' },
  title: { fontSize: 18, fontWeight: '700', color: '#1e293b', marginBottom: 8 },
  body: { fontSize: 13, color: '#64748b', marginBottom: 12 },
  button: { borderRadius: 8, backgroundColor: '#2563eb', paddingHorizontal: 12, paddingVertical: 10, alignItems: 'center' },
  buttonText: { color: '#fff', fontWeight: '600' },
  status: { marginTop: 10, fontSize: 12, color: '#334155' },
  loading: { padding: 16, color: '#64748b' },
});
