import { useCallback, useEffect, useState } from 'react';
import { Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import { router } from 'expo-router';
import { getActiveEntityId, graphqlRequest } from '@/lib/graphql/client';

type CopilotMessage = {
  id: string;
  role: string;
  content: string;
  createdAt: string;
};

const COPILOT_MESSAGES_QUERY = `
  query MobileCopilotMessagesQuery($entityId: String!, $first: Int) {
    copilotMessages(entityId: $entityId, first: $first) {
      edges {
        node {
          id
          role
          content
          createdAt
        }
      }
    }
  }
`;

export default function CopilotScreen() {
  const [messages, setMessages] = useState<CopilotMessage[]>([]);
  const [entityId, setEntityId] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const entityId = await getActiveEntityId();
      if (!entityId) throw new Error('Select an entity on web first.');
      setEntityId(entityId);
      const data = await graphqlRequest<{ copilotMessages: { edges: Array<{ node: CopilotMessage }> } }>(
        COPILOT_MESSAGES_QUERY,
        { entityId, first: 40 },
      );
      setMessages(data.copilotMessages.edges.map((edge) => edge.node));
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to load copilot history');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  return (
    <View style={styles.container}>
      {loading ? <Text style={styles.info}>Loading copilot messages…</Text> : null}
      {error ? <Text style={styles.error}>{error}</Text> : null}
      {!loading && !error && messages.length === 0 ? <Text style={styles.info}>No copilot messages yet.</Text> : null}

      <ScrollView contentContainerStyle={styles.list}>
        {messages.map((msg) => (
          <Pressable
            key={msg.id}
            style={[styles.card, msg.role === 'assistant' ? styles.assistantCard : styles.userCard]}
            onPress={() =>
              router.push({
                pathname: '/(app)/(tabs)/copilot/[messageId]',
                params: { messageId: msg.id, ...(entityId ? { entityId } : {}) },
              })
            }
          >
            <Text style={styles.role}>{msg.role.toUpperCase()}</Text>
            <Text style={styles.content}>{msg.content}</Text>
            <Text style={styles.meta}>{new Date(msg.createdAt).toLocaleString()}</Text>
          </Pressable>
        ))}
      </ScrollView>
    </View>
  );
}

const styles = StyleSheet.create({
  container: { flex: 1, backgroundColor: '#f8fafc', padding: 16 },
  list: { gap: 10, paddingBottom: 24 },
  card: { borderRadius: 10, padding: 12 },
  assistantCard: { backgroundColor: '#ffffff' },
  userCard: { backgroundColor: '#dbeafe' },
  role: { fontSize: 11, color: '#475569', fontWeight: '700' },
  content: { fontSize: 13, color: '#0f172a', marginTop: 4 },
  meta: { fontSize: 11, color: '#64748b', marginTop: 8 },
  info: { color: '#64748b', marginBottom: 10 },
  error: { color: '#dc2626', marginBottom: 10 },
});
