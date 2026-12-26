//! Sharing the report on screen as a file: the report says which one it is, and
//! the header's one action asks for PDF or CSV.

import React, { useEffect, useState } from "react";
import { View } from "react-native";
import { Button, Notice } from "@finops/ui-native";
import { useMutation } from "@tanstack/react-query";

import { Sheet } from "../../components/sheet";
import {
  reportRefusal,
  shareReport,
  type ReportFileRequest,
  type ReportFormat,
} from "../../lib/report-file";
import { queryError } from "../../lib/ui-hooks";

export type OfferFile = (request: ReportFileRequest | null) => void;

/** Tells the page which file this report is, `null` while there is none. */
export function useReportFile(
  offer: OfferFile,
  request: ReportFileRequest | null,
): void {
  const text = JSON.stringify(request);
  useEffect(() => {
    offer(JSON.parse(text) as ReportFileRequest | null);
    return () => offer(null);
  }, [offer, text]);
}

export function ShareReport({
  request,
  open,
  onClose,
}: {
  request: ReportFileRequest | null;
  open: boolean;
  onClose: () => void;
}): React.JSX.Element {
  const [format, setFormat] = useState<ReportFormat>("pdf");
  const share = useMutation({
    mutationFn: (as: ReportFormat) => shareReport(request!, as),
    onSuccess: onClose,
  });
  const choose = (as: ReportFormat) => {
    setFormat(as);
    share.mutate(as);
  };
  return (
    <Sheet
      open={open && request !== null}
      title="Share this report"
      onClose={() => {
        if (share.isPending) return;
        share.reset();
        onClose();
      }}
    >
      <View style={{ gap: 10, paddingBottom: 4 }}>
        {share.error ? (
          <Notice tone="danger">
            {reportRefusal(share.error) ?? queryError(share.error)}
          </Notice>
        ) : null}
        <Button
          block
          icon="file"
          loading={share.isPending && format === "pdf"}
          disabled={share.isPending}
          onPress={() => choose("pdf")}
        >
          PDF
        </Button>
        <Button
          block
          variant="secondary"
          icon="chart"
          loading={share.isPending && format === "csv"}
          disabled={share.isPending}
          onPress={() => choose("csv")}
        >
          CSV
        </Button>
      </View>
    </Sheet>
  );
}
