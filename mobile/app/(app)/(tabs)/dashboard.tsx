import { View, Text, ScrollView, StyleSheet } from 'react-native';
import { Suspense } from 'react';

function DashboardContent() {
  return (
    <ScrollView style={styles.scroll}>
      <View style={styles.card}>
        <Text style={styles.cardTitle}>Financial Overview</Text>
        <Text style={styles.cardBody}>
          Connect your accounts to view real-time financial insights powered by AI.
        </Text>
      </View>
      <View style={styles.card}>
        <Text style={styles.cardTitle}>AI Copilot</Text>
        <Text style={styles.cardBody}>Tap Copilot tab for AI-powered accounting assistance.</Text>
      </View>
    </ScrollView>
  );
}

export default function DashboardScreen() {
  return (
    <Suspense fallback={<Text style={styles.loading}>Loading…</Text>}>
      <DashboardContent />
    </Suspense>
  );
}

const styles = StyleSheet.create({
  scroll: { flex: 1, backgroundColor: '#f8fafc', padding: 16 },
  card: { backgroundColor: '#fff', borderRadius: 12, padding: 16, marginBottom: 12, shadowColor: '#000', shadowOpacity: 0.05, shadowRadius: 4, elevation: 2 },
  cardTitle: { fontSize: 15, fontWeight: '600', color: '#1e293b', marginBottom: 4 },
  cardBody: { fontSize: 13, color: '#64748b', lineHeight: 20 },
  loading: { padding: 16, color: '#64748b' },
});
