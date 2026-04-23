import { Tabs } from 'expo-router';
import { useEffect } from 'react';
import { router } from 'expo-router';
import { AuthStorage } from '@/lib/auth/storage';

export default function AppLayout() {
  useEffect(() => {
    AuthStorage.getToken().then((token) => {
      if (!token) router.replace('/(auth)/login');
    });
  }, []);

  return (
    <Tabs screenOptions={{ tabBarActiveTintColor: '#2563eb' }}>
      <Tabs.Screen name="(tabs)" options={{ headerShown: false, title: 'App' }} />
    </Tabs>
  );
}
