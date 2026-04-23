import { View, Text, TextInput, TouchableOpacity, StyleSheet, ScrollView } from 'react-native';
import { Suspense, useState } from 'react';

const MOCK_CHANNELS = ['# general', '# accounting', '# payroll'];

export default function ChatScreen() {
  const [selected, setSelected] = useState(MOCK_CHANNELS[0]);
  const [draft, setDraft] = useState('');

  return (
    <Suspense fallback={<Text style={styles.loading}>Loading…</Text>}>
      <View style={styles.container}>
        {/* Channel list */}
        <ScrollView horizontal style={styles.channelBar} showsHorizontalScrollIndicator={false}>
          {MOCK_CHANNELS.map((ch) => (
            <TouchableOpacity
              key={ch}
              style={[styles.channelChip, selected === ch && styles.channelChipActive]}
              onPress={() => setSelected(ch)}
            >
              <Text style={[styles.channelChipText, selected === ch && styles.channelChipTextActive]}>{ch}</Text>
            </TouchableOpacity>
          ))}
        </ScrollView>
        {/* Messages */}
        <View style={styles.messagesArea}>
          <Text style={styles.empty}>No messages yet in {selected}</Text>
          <Text style={styles.hint}>Real-time chat powered by GraphQL subscriptions</Text>
        </View>
        {/* Input */}
        <View style={styles.inputRow}>
          <TextInput
            style={styles.input}
            placeholder={`Message ${selected}`}
            value={draft}
            onChangeText={setDraft}
          />
          <TouchableOpacity style={styles.sendBtn}>
            <Text style={styles.sendBtnText}>↑</Text>
          </TouchableOpacity>
        </View>
      </View>
    </Suspense>
  );
}

const styles = StyleSheet.create({
  container: { flex: 1, backgroundColor: '#f8fafc' },
  channelBar: { flexGrow: 0, paddingHorizontal: 12, paddingVertical: 8, borderBottomWidth: 1, borderBottomColor: '#e2e8f0', backgroundColor: '#fff' },
  channelChip: { borderRadius: 16, paddingHorizontal: 12, paddingVertical: 6, marginRight: 8, backgroundColor: '#f1f5f9' },
  channelChipActive: { backgroundColor: '#2563eb' },
  channelChipText: { fontSize: 13, color: '#475569' },
  channelChipTextActive: { color: '#fff' },
  messagesArea: { flex: 1, justifyContent: 'center', alignItems: 'center', padding: 24 },
  empty: { fontSize: 14, color: '#94a3b8' },
  hint: { fontSize: 12, color: '#cbd5e1', marginTop: 4 },
  inputRow: { flexDirection: 'row', padding: 12, borderTopWidth: 1, borderTopColor: '#e2e8f0', backgroundColor: '#fff', alignItems: 'center' },
  input: { flex: 1, borderWidth: 1, borderColor: '#e2e8f0', borderRadius: 20, paddingHorizontal: 14, paddingVertical: 8, fontSize: 14, backgroundColor: '#f8fafc' },
  sendBtn: { marginLeft: 8, width: 36, height: 36, borderRadius: 18, backgroundColor: '#2563eb', alignItems: 'center', justifyContent: 'center' },
  sendBtnText: { color: '#fff', fontSize: 16, fontWeight: '700' },
  loading: { padding: 16, color: '#64748b' },
});
