import React from "react";
import { Linking } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import { Button } from "@finops/ui-native";

import {
  DocumentSources,
  useDocumentSource,
} from "../src/components/document-source";
import {
  CaptureDenied,
  DocumentTooLarge,
  pickFrom,
  uploadDocument,
  type PickedDocument,
} from "../src/lib/documents";
import { registerEvidence } from "../src/lib/money-out";
import { UploadScreen } from "../src/screens/money-out/UploadScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => true }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/documents", () => ({
  ...jest.requireActual("../src/lib/documents"),
  pickFrom: jest.fn(),
  uploadDocument: jest.fn(),
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1" }),
}));
jest.mock("../src/lib/money-out", () => ({ registerEvidence: jest.fn() }));
jest.mock("@finops/api-client", () => ({
  ...jest.requireActual("@finops/api-client"),
  documentApi: { start: jest.fn(async () => undefined) },
}));

const pick = jest.mocked(pickFrom);
const photo: PickedDocument = {
  uri: "file:///cache/shot.jpg",
  name: "photo-20261225-104233.jpg",
  mimeType: "image/jpeg",
  size: 900_000,
};

afterEach(() => {
  stopQueries();
  jest.clearAllMocks();
  jest.restoreAllMocks();
});

describe("where a document comes from", () => {
  it("offers the camera, the photo library and Files, each by name", () => {
    mountScreen(<DocumentSources onPicked={jest.fn()} />);
    for (const label of ["Take a photo", "Photo library", "Files"])
      expect(screen.getByRole("button", { name: label })).toBeTruthy();
  });

  it("hands over what the chosen source gave", async () => {
    pick.mockResolvedValue(photo);
    const picked = jest.fn();
    mountScreen(<DocumentSources onPicked={picked} />);
    fireEvent.press(screen.getByRole("button", { name: "Take a photo" }));
    await waitFor(() => expect(picked).toHaveBeenCalledWith(photo));
    expect(pick).toHaveBeenCalledWith("camera");

    fireEvent.press(screen.getByRole("button", { name: "Photo library" }));
    await waitFor(() => expect(pick).toHaveBeenCalledWith("library"));
    fireEvent.press(screen.getByRole("button", { name: "Files" }));
    await waitFor(() => expect(pick).toHaveBeenCalledWith("files"));
  });

  it("does nothing when the person backs out", async () => {
    pick.mockResolvedValue(null);
    const picked = jest.fn();
    mountScreen(<DocumentSources onPicked={picked} />);
    fireEvent.press(screen.getByRole("button", { name: "Files" }));
    await waitFor(() => expect(pick).toHaveBeenCalled());
    expect(picked).not.toHaveBeenCalled();
    expect(screen.queryByText("Open Settings")).toBeNull();
  });

  it("says so when the camera is refused, with a way to Settings, and keeps the other sources", async () => {
    const settings = jest
      .spyOn(Linking, "openSettings")
      .mockResolvedValue(undefined);
    pick.mockRejectedValueOnce(new CaptureDenied("camera", false));
    const picked = jest.fn();
    mountScreen(<DocumentSources onPicked={picked} />);
    fireEvent.press(screen.getByRole("button", { name: "Take a photo" }));
    expect(await screen.findByText(/can’t use the camera/)).toBeTruthy();
    fireEvent.press(screen.getByText("Open Settings"));
    expect(settings).toHaveBeenCalled();

    pick.mockResolvedValue(photo);
    fireEvent.press(screen.getByRole("button", { name: "Photo library" }));
    await waitFor(() => expect(picked).toHaveBeenCalledWith(photo));
    expect(screen.queryByText(/can’t use the camera/)).toBeNull();
  });

  it("says so when a file is over 25 MB, without a Settings action", async () => {
    pick.mockRejectedValue(new DocumentTooLarge());
    mountScreen(<DocumentSources onPicked={jest.fn()} />);
    fireEvent.press(screen.getByRole("button", { name: "Files" }));
    expect(await screen.findByText(/larger than 25 MB/)).toBeTruthy();
    expect(screen.queryByText("Open Settings")).toBeNull();
  });
});

describe("a button that attaches a document", () => {
  function Attach({
    onResult,
  }: {
    onResult: (document: PickedDocument | null) => void;
  }): React.JSX.Element {
    const source = useDocumentSource("Receipt");
    return (
      <>
        <Button onPress={() => void source.choose().then(onResult)}>
          Attach receipt
        </Button>
        {source.sheet}
      </>
    );
  }

  it("opens the sources in a sheet and settles with the document", async () => {
    pick.mockResolvedValue(photo);
    const result = jest.fn();
    mountScreen(<Attach onResult={result} />);
    expect(screen.queryByLabelText("Take a photo")).toBeNull();
    fireEvent.press(screen.getByText("Attach receipt"));
    fireEvent.press(await screen.findByLabelText("Take a photo"));
    await waitFor(() => expect(result).toHaveBeenCalledWith(photo));
    await waitFor(() =>
      expect(screen.queryByLabelText("Take a photo") === null).toBe(true),
    );
  });

  it("answers nothing chosen when the sheet is closed or the screen goes away", async () => {
    const result = jest.fn();
    const view = mountScreen(<Attach onResult={result} />);
    fireEvent.press(screen.getByText("Attach receipt"));
    await screen.findByLabelText("Files");
    view.unmount();
    await waitFor(() => expect(result).toHaveBeenCalledWith(null));
  });

  it("stays open when the person backs out of the camera", async () => {
    pick.mockResolvedValue(null);
    const result = jest.fn();
    mountScreen(<Attach onResult={result} />);
    fireEvent.press(screen.getByText("Attach receipt"));
    fireEvent.press(await screen.findByLabelText("Take a photo"));
    await waitFor(() => expect(pick).toHaveBeenCalled());
    await act(async () => undefined);
    expect(screen.getByLabelText("Files")).toBeTruthy();
    expect(result).not.toHaveBeenCalled();
  });
});

describe("Add a document", () => {
  it("takes a photo through the same upload and extraction path as a file", async () => {
    pick.mockResolvedValue(photo);
    jest.mocked(uploadDocument).mockResolvedValue({
      id: "m1",
      bucket: "media",
      object_key: "t/m1",
      checksum_sha256: "abc",
      size_bytes: 900_000,
      original_filename: photo.name,
    } as never);
    jest.mocked(registerEvidence).mockResolvedValue({
      receipt: { result: { evidence_id: "ev-1" } },
    } as never);
    mountScreen(<UploadScreen />);
    fireEvent.press(screen.getByRole("button", { name: "Take a photo" }));
    await waitFor(() =>
      expect(mockPush).toHaveBeenCalledWith("/money/documents/ev-1"),
    );
    expect(uploadDocument).toHaveBeenCalledWith(photo);
    expect(jest.mocked(registerEvidence).mock.calls[0]![0]).toMatchObject({
      document_type: "SUPPLIER_BILL",
      source_media_object_id: "m1",
      size_bytes: 900_000,
      book_id: "book-1",
      detail: { original_filename: photo.name },
    });
  });

  it("keeps the photo for a retry when saving fails, without taking it again", async () => {
    pick.mockResolvedValue(photo);
    jest
      .mocked(uploadDocument)
      .mockRejectedValueOnce(new Error("Upload failed (503)"))
      .mockResolvedValue({ id: "m1", size_bytes: 1 } as never);
    jest.mocked(registerEvidence).mockResolvedValue({
      receipt: { result: { evidence_id: "ev-2" } },
    } as never);
    mountScreen(<UploadScreen />);
    fireEvent.press(screen.getByRole("button", { name: "Photo library" }));
    expect(await screen.findByText("Upload failed (503)")).toBeTruthy();
    fireEvent.press(screen.getByText("Retry saving this document"));
    await waitFor(() =>
      expect(mockPush).toHaveBeenCalledWith("/money/documents/ev-2"),
    );
    expect(pick).toHaveBeenCalledTimes(1);
  });
});
