import React, { useEffect, useRef, useState } from "react";
import { View } from "react-native";
import { Button, NText, Notice, TextField, useTheme } from "@finops/ui-native";

import { pairLocalServer, rememberedLocalServer } from "../lib/local-pairing";
import { runtimeConfig } from "../lib/config";
import { normalizeLocalServerUrl } from "../lib/local-server";

/** A manual development connection: no code or token is bundled or linked. */
export function LocalPairingForm({
  disabled = false,
  onBusyChange,
}: {
  disabled?: boolean;
  onBusyChange: (busy: boolean) => void;
}): React.JSX.Element | null {
  const { colors } = useTheme();
  const [server, setServer] = useState(() => {
    try {
      return normalizeLocalServerUrl(runtimeConfig().apiBaseUrl);
    } catch {
      return "";
    }
  });
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const mounted = useRef(true);
  const edited = useRef(false);
  useEffect(() => {
    mounted.current = true;
    void rememberedLocalServer().then((saved) => {
      if (mounted.current && !edited.current && saved) setServer(saved);
    });
    return () => {
      mounted.current = false;
    };
  }, []);
  if (!__DEV__) return null;

  const pair = async () => {
    if (busy || disabled) return;
    const pairingCode = code;
    setCode("");
    setError(null);
    setBusy(true);
    onBusyChange(true);
    try {
      await pairLocalServer(server, pairingCode);
      // The shared auth listener opens the signed-in application.
    } catch (failure) {
      if (mounted.current)
        setError(
          failure instanceof Error
            ? failure.message
            : "Pairing did not finish. Generate a new code on your Mac.",
        );
    } finally {
      if (mounted.current) {
        setBusy(false);
        onBusyChange(false);
      }
    }
  };

  return (
    <View style={{ gap: 12, marginTop: 24 }}>
      <NText variant="headingSm">Connect to your Mac</NText>
      <NText variant="small" color={colors.textSecondary}>
        Use the server address and one-time code shown on your Mac. Keep both
        devices on the same trusted Wi-Fi network.
      </NText>
      <TextField
        value={server}
        onChangeText={(value) => {
          edited.current = true;
          setServer(value);
        }}
        accessibilityLabel="Mac server address"
        placeholder="http://192.168.1.10:8483"
        autoCapitalize="none"
        autoCorrect={false}
        keyboardType="url"
        maxLength={512}
        editable={!busy && !disabled}
      />
      <TextField
        value={code}
        onChangeText={setCode}
        accessibilityLabel="Pairing code"
        placeholder="One-time pairing code"
        autoCapitalize="none"
        autoCorrect={false}
        secureTextEntry
        autoComplete="off"
        maxLength={256}
        editable={!busy && !disabled}
      />
      {error ? (
        <Notice tone="warning" title="Connection did not finish">
          {error}
        </Notice>
      ) : null}
      <Button
        variant="primary"
        size="lg"
        block
        loading={busy}
        disabled={busy || disabled || !server.trim() || !code.trim()}
        onPress={() => void pair()}
      >
        Connect to local workspace
      </Button>
    </View>
  );
}
