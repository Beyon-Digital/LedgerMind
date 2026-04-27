import { Suspense, useState } from 'react';
import { View, Text, StyleSheet, TextInput, Pressable } from 'react-native';
import * as SecureStore from 'expo-secure-store';

const API_URL = process.env.EXPO_PUBLIC_API_URL ?? 'http://localhost:8000';

const CREATE_INVOICE_MUTATION = `
  mutation RelayCreateInvoiceFlowMutation($input: CreateInvoiceInput!) {
    createInvoice(input: $input) {
      id
      invoiceNumber
      status
    }
  }
`;

const SEND_INVOICE_MUTATION = `
  mutation RelaySendInvoiceFlowMutation($invoiceId: GlobalID!) {
    sendInvoice(invoiceId: $invoiceId) {
      id
      invoiceNumber
      status
    }
  }
`;

export default function InvoicesScreen() {
  const [counterparty, setCounterparty] = useState('Mobile Client');
  const [status, setStatus] = useState<string | null>(null);
  const [draftInvoiceId, setDraftInvoiceId] = useState<string | null>(null);

  async function executeMutation<T>(query: string, variables: Record<string, unknown>) {
    const token = await SecureStore.getItemAsync('access_token');
    const response = await fetch(`${API_URL}/api/graphql`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        ...(token ? { Authorization: `Bearer ${token}` } : {}),
      },
      body: JSON.stringify({ query, variables }),
    });
    const payload = await response.json();
    if (!response.ok || payload.errors?.length) {
      throw new Error(payload.errors?.[0]?.message ?? 'GraphQL mutation failed');
    }
    return payload.data as T;
  }

  async function createInvoice() {
    try {
      const today = new Date();
      const dueDate = new Date(today);
      dueDate.setDate(today.getDate() + 14);
      const entityId = await SecureStore.getItemAsync('active_entity_id');
      if (!entityId) {
        setStatus('Select an entity on web first.');
        return;
      }
      const payload = await executeMutation<{ createInvoice: { id: string; invoiceNumber: string } }>(
        CREATE_INVOICE_MUTATION,
        {
          input: {
            entityId,
            counterparty,
            issueDate: today.toISOString().slice(0, 10),
            dueDate: dueDate.toISOString().slice(0, 10),
            currency: 'USD',
            lineItems: [{ description: 'Mobile service retainer', quantity: 1, unitPrice: '500.00', taxRate: '0.00' }],
          },
        },
      );
      const invoice = payload.createInvoice;
      setDraftInvoiceId(invoice.id);
      setStatus(`Created draft ${invoice.invoiceNumber ?? invoice.id}`);
    } catch (error) {
      setStatus(error instanceof Error ? error.message : 'Invoice mutation failed');
    }
  }

  async function sendInvoice() {
    if (!draftInvoiceId) {
      setStatus('Create a draft invoice first.');
      return;
    }
    try {
      const payload = await executeMutation<{ sendInvoice: { invoiceNumber: string; status: string } }>(
        SEND_INVOICE_MUTATION,
        { invoiceId: draftInvoiceId },
      );
      setStatus(`Sent ${payload.sendInvoice.invoiceNumber} (${payload.sendInvoice.status})`);
      setDraftInvoiceId(null);
    } catch (error) {
      setStatus(error instanceof Error ? error.message : 'Send invoice mutation failed');
    }
  }

  return (
    <Suspense fallback={<Text style={styles.loading}>Loading…</Text>}>
      <View style={styles.container}>
        <Text style={styles.title}>Invoices</Text>
        <Text style={styles.body}>Create and send invoices from mobile using GraphQL mutations.</Text>
        <TextInput
          value={counterparty}
          onChangeText={setCounterparty}
          style={styles.input}
          placeholder="Counterparty"
        />
        <Pressable style={styles.button} onPress={createInvoice}>
          <Text style={styles.buttonText}>Create draft invoice</Text>
        </Pressable>
        <Pressable style={[styles.button, styles.secondaryButton]} onPress={sendInvoice}>
          <Text style={styles.buttonText}>Send latest draft</Text>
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
  button: { borderRadius: 8, backgroundColor: '#2563eb', paddingHorizontal: 12, paddingVertical: 10, alignItems: 'center', marginTop: 8 },
  secondaryButton: { backgroundColor: '#0f766e' },
  buttonText: { color: '#fff', fontWeight: '600' },
  status: { marginTop: 10, fontSize: 12, color: '#334155' },
  loading: { padding: 16, color: '#64748b' },
});
