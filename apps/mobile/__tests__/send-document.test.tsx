//! Sending an invoice from the phone: the person is told who it goes to before
//! anything leaves, and is told in words when it did not.

import React from "react";
import { Share } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import { ApiError } from "@finops/api-client";

import { answered } from "../src/lib/attempt-key";
import { openDocumentPdf } from "../src/lib/documents";
import { sendingRefusal } from "../src/lib/sending";
import { SendScreen } from "../src/screens/money/SendScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt } from "../test-support/stand-in";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => true }),
  useLocalSearchParams: () => ({ headerId: "h1" }),
}));
jest.mock("../src/components/shell", () => {
  const { Pressable } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      headerActions = [],
      children,
    }: {
      headerActions?: { label: string; onPress: () => void }[];
      children: React.ReactNode;
    }) => (
      <>
        {headerActions.map((action) => (
          <Pressable
            key={action.label}
            accessibilityLabel={action.label}
            onPress={action.onPress}
          />
        ))}
        {children}
      </>
    ),
  };
});
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
}));
jest.mock("../src/lib/auth", () => ({
  freshAccessToken: async () => "session",
  readAccessToken: () => "session",
}));
const mockDownload = jest.fn();
const mockShareFile = jest.fn();
const mockSaid = { text: "" };
jest.mock("expo-file-system/legacy", () => ({
  cacheDirectory: "file:///cache/",
  FileSystemSessionType: { BACKGROUND: 0, FOREGROUND: 1 },
  downloadAsync: (...args: unknown[]) => mockDownload(...args),
  readAsStringAsync: async () => mockSaid.text,
  deleteAsync: async () => undefined,
}));
jest.mock("expo-sharing", () => ({
  shareAsync: (...args: unknown[]) => mockShareFile(...args),
}));

const server = new StandIn();
const URL_LINK = "https://books.test/d/abc";
const link = {
  link_id: "l1",
  state: "LIVE",
  url: URL_LINK,
  created_at: "2026-12-24T09:30:00Z",
  expires_at: "2027-03-24T09:30:00Z",
  views: 2,
};
const delivery = (patch = {}) => ({
  intent_id: "i1",
  status: "DELIVERED",
  recipient_address: "accounts@northstar.test",
  purpose: "DOCUMENT",
  created_at: "2026-12-24T09:30:00Z",
  reason: null,
  link_views: 1,
  ...patch,
});
beforeEach(() => {
  jest.clearAllMocks();
  server.sent = [];
  server.answer = () => receipt("SUCCEEDED", { result: { intent_id: "i2" } });
  server.reads = {
    "commercial/get_header": {
      header_id: "h1",
      kind: "INVOICE",
      status: "ISSUED",
      party_id: "p1",
      document_number: "INV-42",
      currency: "INR",
      gross_total: "184520.5000",
      row_version: 2,
    },
    "commercial/list_contacts": page([
      {
        id: "c1",
        party_id: "p1",
        name: "Northstar Labs",
        email: "accounts@northstar.test",
      },
    ]),
    "integrations/list_document_deliveries": page([]),
    "commercial/list_document_links": page([]),
    "commercial/get_email_preferences": {
      reminders_blocked: false,
      all_blocked: false,
      events: [],
    },
  };
  server.start();
});
afterEach(() => {
  stopQueries();
  server.stop();
  jest.restoreAllMocks();
});

const sendButton = async () => {
  const found = await screen.findByText("Not sent yet");
  expect(found).toBeTruthy();
  return screen.getByText("Send");
};
const confirmSend = () => fireEvent.press(screen.getAllByText("Send").at(-1)!);

describe("sending an invoice", () => {
  it("names the recipient and the amount, and sends only on the second press", async () => {
    mountScreen(<SendScreen />);
    fireEvent.press(await sendButton());
    expect(screen.getByText("Send INV-42?")).toBeTruthy();
    expect(
      screen.getByText("To accounts@northstar.test · ₹1,84,520.50"),
    ).toBeTruthy();
    expect(server.sent).toHaveLength(0);
    confirmSend();
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]).toMatchObject({
      operation: "document_delivery.dispatch",
      payload: { header_id: "h1", channel: "EMAIL", purpose: null },
    });
  });

  it("says that email is not set up, as an answer and not as a lost one", async () => {
    // 501, as the server sends it. The shared client tries that again and then
    // looks the command up; the reason has to come through all of it.
    server.answer = () =>
      new Response(
        JSON.stringify({
          error: {
            code: "FEATURE_UNAVAILABLE",
            message: "email_not_configured",
          },
        }),
        { status: 501 },
      );
    mountScreen(<SendScreen />);
    fireEvent.press(await sendButton());
    confirmSend();
    expect(
      await screen.findByText("Email is not set up for this app yet."),
    ).toBeTruthy();
    const off = new ApiError(
      501,
      "server",
      "[FEATURE_UNAVAILABLE] email_not_configured (501)",
    );
    expect(sendingRefusal(off)).toBe("Email is not set up for this app yet.");
    expect(answered(off)).toBe(true);
    expect(answered(new ApiError(503, "server", "down"))).toBe(false);
  });

  it("does not take a refusal for a sent email", async () => {
    server.answer = () =>
      receipt("DENIED", { error_reason: "x", result: null });
    mountScreen(<SendScreen />);
    fireEvent.press(await sendButton());
    confirmSend();
    expect(await screen.findByText("It could not be sent.")).toBeTruthy();
    expect(screen.getByText("Send INV-42?")).toBeTruthy();
  });

  it("keeps one email one email through a lost answer, and sends another when asked again", async () => {
    server.reads["integrations/list_document_deliveries"] = page([delivery()]);
    server.answer = () => new TypeError("lost");
    mountScreen(<SendScreen />);
    expect(await screen.findByText("Opened once")).toBeTruthy();
    fireEvent.press(screen.getByText("Send again"));
    confirmSend();
    fireEvent.press(await screen.findByText("Try again"));
    await waitFor(() => expect(server.sent.length).toBeGreaterThan(3));
    const first = server.sent[0]!;
    expect(first.payload.purpose).toMatch(/^RESEND-\d+$/);
    for (const again of server.sent) expect(again).toEqual(first);
  });

  it("offers nothing to someone who asked for no email, or who has no address", async () => {
    server.reads["commercial/get_email_preferences"] = {
      all_blocked: true,
      reminders_blocked: true,
      events: [],
    };
    const blocked = mountScreen(<SendScreen />);
    expect(
      await screen.findByText("Northstar Labs asked not to receive email."),
    ).toBeTruthy();
    expect(screen.queryByText("Send") === null).toBe(true);
    blocked.unmount();

    server.reads["commercial/list_contacts"] = page([
      { id: "c1", party_id: "p1", name: "Northstar Labs", email: null },
    ]);
    mountScreen(<SendScreen />);
    fireEvent.press(await screen.findByText("Add an email address"));
    expect(mockPush).toHaveBeenCalledWith("/contacts/p1");
  });

  it("says why an email was not sent, and can try it again", async () => {
    server.reads["integrations/list_document_deliveries"] = page([
      delivery({ status: "DEAD", reason: "send_failed:mail_gateway_refused" }),
    ]);
    mountScreen(<SendScreen />);
    expect(await screen.findByText("Not sent")).toBeTruthy();
    expect(screen.getByText("The email address was refused.")).toBeTruthy();
    expect(
      screen.getByLabelText("Try again: accounts@northstar.test"),
    ).toBeTruthy();
  });
});

describe("the customer's link", () => {
  it("is shared through the phone's own sheet, and made only when there is none", async () => {
    const share = jest
      .spyOn(Share, "share")
      .mockResolvedValue({ action: "sharedAction" } as never);
    server.answer = () => {
      server.reads["commercial/list_document_links"] = page([link]);
      return receipt("SUCCEEDED", { result: { link_id: "l1" } });
    };
    mountScreen(<SendScreen />);
    await sendButton();
    fireEvent.press(screen.getByLabelText("Share a customer link"));
    await waitFor(() =>
      expect(share).toHaveBeenCalledWith({ message: URL_LINK }),
    );
    expect(server.sent[0]).toMatchObject({
      operation: "commercial.document_link.create",
      payload: { header_id: "h1", expires_in_days: 90 },
    });
    await screen.findByText("Opened 2 times");
    fireEvent.press(screen.getByLabelText("Share a customer link"));
    await act(async () => undefined);
    expect(share).toHaveBeenCalledTimes(2);
    expect(server.sent).toHaveLength(1);
  });
});

describe("the PDF", () => {
  it("opens in the system sheet under the document's number", async () => {
    mockDownload.mockResolvedValue({ status: 200 });
    await openDocumentPdf("h1", "INV/42");
    expect(mockDownload.mock.calls[0]![1]).toBe("file:///cache/INV-42.pdf");
    // A background download would wait for a connection instead of failing.
    expect(mockDownload.mock.calls[0]![2]).toMatchObject({ sessionType: 1 });
    expect(mockShareFile).toHaveBeenCalledWith("file:///cache/INV-42.pdf", {
      mimeType: "application/pdf",
      UTI: "com.adobe.pdf",
    });
  });

  it("has an old document's facts recorded once, then opens", async () => {
    mockSaid.text = '{"error":{"message":"presentation_not_captured"}}';
    mockDownload
      .mockResolvedValueOnce({ status: 409 })
      .mockResolvedValueOnce({ status: 200 });
    await openDocumentPdf("h1", "INV-42");
    expect(server.sent[0]).toMatchObject({
      operation: "commercial.document.capture_presentation",
      payload: { header_id: "h1" },
    });
    expect(mockShareFile).toHaveBeenCalledTimes(1);
  });

  it("is never a saved error page, and says why there is none", async () => {
    mockSaid.text = '{"error":{"message":"unsupported_glyphs:U+0905"}}';
    mockDownload.mockResolvedValue({ status: 422 });
    const refused = await openDocumentPdf("h1", "INV-42").catch((e) => e);
    expect(sendingRefusal(refused)).toMatch(
      /cannot show some of these letters/,
    );
    mockDownload.mockRejectedValue(new Error("offline"));
    await expect(openDocumentPdf("h1", "INV-42")).rejects.toMatchObject({
      kind: "network",
    });
    expect(mockShareFile).not.toHaveBeenCalled();
  });
});
