import { useEffect, useState } from 'react';
import { useLocalSearchParams } from 'expo-router';
import { ScrollView, StyleSheet, Text, View } from 'react-native';
import { graphqlRequest } from '@/lib/graphql/client';

type CopilotMessageDetail = {
  id: string;
  role: string;
  content: string;
  createdAt: string;
};

type CopilotSuggestion = {
  id: string;
  type: string;
  description: string;
  status: string;
};

const COPILOT_MESSAGE_DETAIL_QUERY = `
  query MobileCopilotMessageDetailQuery($id: ID!) {
    node(id: $id) {
      ... on CopilotMessage {
        id
        role
        content
        createdAt
      }
    }
  }
`;

const COPILOT_SUGGESTIONS_QUERY = `
  query MobileCopilotSuggestionsQuery($entityId: String!, $first: Int) {
    copilotSuggestions(entityId: $entityId, first: $first) {
      edges {
        node {
          id
          type
          description
          status
        }
      }
    }
  }
`;

export default function CopilotMessageDetailScreen() {
  const { messageId, entityId } = useLocalSearchParams<{ messageId: string; entityId?: string }>();
  const [message, setMessage] = useState<CopilotMessageDetail | null>(null);
  const [suggestions, setSuggestions] = useState<CopilotSuggestion[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    async function load() {
      if (!messageId) return;
      setLoading(true);
      setError(null);
      try {
        const messageData = await graphqlRequest<{ node: CopilotMessageDetail | null }>(COPILOT_MESSAGE_DETAIL_QUERY, {
          id: messageId,
        });
        setMessage(messageData.node);

        if (entityId) {
          const suggestionData = await graphqlRequest<{ copilotSuggestions: { edges: Array<{ node: CopilotSuggestion }> } }>(
            COPILOT_SUGGESTIONS_QUERY,
            { entityId, first: 20 },
          );
          setSuggestions(suggestionData.copilotSuggestions.edges.map((edge) => edge.node));
        }
      } catch (err) {
        setError(err instanceof Error ? err.message : 'Failed to load copilot detail');
      } finally {
        setLoading(false);
      }
    }

    load();
  }, [messageId, entityId]);

  if (loading) return <Text style={styles.info}>Loading message detail…</Text>;
  if (error) return <Text style={styles.error}>{error}</Text>;
  if (!message) return <Text style={styles.info}>Message not found.</Text>;

  return (
    <ScrollView style={styles.container} contentContainerStyle={styles.content}>
      <View style={styles.card}>
        <Text style={styles.title}>{message.role.toUpperCase()}</Text>
        <Text style={styles.meta}>{new Date(message.createdAt).toLocaleString()}</Text>
        <Text style={styles.body}>{message.content}</Text>
      </View>

      <View style={styles.card}>
        <Text style={styles.title}>Related suggestions</Text>
        {suggestions.slice(0, 5).map((suggestion) => (
          <View key={suggestion.id} style={styles.suggestionRow}>
            <Text style={styles.suggestionType}>{suggestion.type}</Text>
            <Text style={styles.meta}>{suggestion.status}</Text>
            <Text style={styles.body}>{suggestion.description}</Text>
          </View>
        ))}
        {suggestions.length === 0 ? <Text style={styles.meta}>No suggestions available.</Text> : null}
      </View>
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  container: { flex: 1, backgroundColor: '#f8fafc' },
  content: { padding: 16, gap: 12 },
  card: { backgroundColor: '#fff', borderRadius: 10, padding: 12 },
  title: { fontSize: 14, fontWeight: '700', color: '#0f172a', marginBottom: 4 },
  meta: { fontSize: 11, color: '#64748b', marginBottom: 4 },
  body: { fontSize: 13, color: '#1e293b' },
  suggestionRow: { borderTopWidth: 1, borderTopColor: '#f1f5f9', paddingTop: 8, marginTop: 8 },
  suggestionType: { fontSize: 12, fontWeight: '600', color: '#334155' },
  info: { padding: 16, color: '#64748b' },
  error: { padding: 16, color: '#dc2626' },
});
