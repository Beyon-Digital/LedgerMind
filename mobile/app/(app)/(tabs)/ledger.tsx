import { View, Text, StyleSheet } from 'react-native';
import { Suspense } from 'react';

export default function LedgerScreen() {
  return (
    <Suspense fallback={<Text style={styles.loading}>Loading…</Text>}>
      <View style={styles.container}>
        <Text style={styles.title}>Chart of Accounts</Text>
        <Text style={styles.body}>Journal entries and account balances will appear here.</Text>
      </View>
    </Suspense>
  );
}

const styles = StyleSheet.create({
  container: { flex: 1, padding: 16, backgroundColor: '#f8fafc' },
  title: { fontSize: 18, fontWeight: '700', color: '#1e293b', marginBottom: 8 },
  body: { fontSize: 13, color: '#64748b' },
  loading: { padding: 16, color: '#64748b' },
});
