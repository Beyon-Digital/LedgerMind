import { Suspense, useState } from 'react';
import { View, Text, StyleSheet, TextInput, Pressable } from 'react-native';
import * as SecureStore from 'expo-secure-store';

const API_URL = process.env.EXPO_PUBLIC_API_URL ?? 'http://localhost:8000';

export default function InvoicesScreen() {
  const [counterparty, setCounterparty] = useState('Mobile Client');
  const [status, setStatus] = useState<string | null>(null);

  async function createInvoice() {
    const token = await SecureStore.getItemAsync('access_token');
    const today = new Date();
    const dueDate = new Date(today);
    dueDate.setDate(today.getDate() + 14);
    const mutation = `
      mutation CreateInvoice($input: CreateInvoiceInput!) {
        createInvoice(input: $input) {
          id
          invoiceNumber
          status
        }
      }
    `;
    const entityId = await SecureStore.getItemAsync('active_entity_id');
    if (!entityId) {
      setStatus('Select an entity on web first.');
      return;
    }
    const response = await fetch(`${API_URL}/api/graphql`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        ...(token ? { Authorization: `Bearer ${token}` } : {}),
      },
      body: JSON.stringify({
        query: mutation,
        variables: {
          input: {
            entityId,
            counterparty,
            issueDate: today.toISOString().slice(0, 10),
            dueDate: dueDate.toISOString().slice(0, 10),
            currency: 'USD',
            lineItems: [{ description: 'Mobile service retainer', quantity: 1, unitPrice: '500.00', taxRate: '0.00' }],
          },
        },
      }),
    });
    const payload = await response.json();
    if (!response.ok || payload.errors?.length) {
      setStatus(payload.errors?.[0]?.message ?? 'Invoice mutation failed');
      return;
    }
    const invoice = payload.data?.createInvoice;
    setStatus(`Created ${invoice?.invoiceNumber ?? invoice?.id}`);
  }

  return (
    <Suspense fallback={<Text style={styles.loading}>Loading…</Text>}>
      <View style={styles.container}>
        <Text style={styles.title}>Invoices</Text>
        <Text style={styles.body}>Create and manage invoices for your clients.</Text>
        <TextInput
          value={counterparty}
          onChangeText={setCounterparty}
          style={styles.input}
          placeholder="Counterparty"
        />
        <Pressable style={styles.button} onPress={createInvoice}>
          <Text style={styles.buttonText}>Create test invoice</Text>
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
  input: { borderWidth: 1, borderColor: '#cbd5e1', borderRadius: 8, paddingHorizontal: 10, paddingVertical: 8, backgroundColor: '#fff', marginBottom: 10 },
  button: { borderRadius: 8, backgroundColor: '#2563eb', paddingHorizontal: 12, paddingVertical: 10, alignItems: 'center' },
  buttonText: { color: '#fff', fontWeight: '600' },
  status: { marginTop: 10, fontSize: 12, color: '#334155' },
  loading: { padding: 16, color: '#64748b' },
});
