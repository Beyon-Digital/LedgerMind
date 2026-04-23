import { Stack } from 'expo-router';
import { RelayProvider } from '@/lib/relay/RelayProvider';

export default function RootLayout() {
  return (
    <RelayProvider>
      <Stack>
        <Stack.Screen name="(auth)" options={{ headerShown: false }} />
        <Stack.Screen name="(app)" options={{ headerShown: false }} />
      </Stack>
    </RelayProvider>
  );
}
