# GST section preparation and official offline import

Verified on 29 October 2026 against the GST Portal's public [Returns Offline Tool download page](https://www.gst.gov.in/download/returns). The page lists **V3.2.4**, links the archive below, and publishes its SHA-256 checksum. The downloaded archive matched the published checksum. The Windows installer was not executed.

- Archive: https://tutorial.gst.gov.in/offlineutilities/returns/gst_offline_tool.zip
- SHA-256: `f0a7d6f66bf71b30e9ecd045a664dda428c8fac239f51127d656e6faac60e312`
- Inspected: `Readme.txt`, `ReleaseNotes.txt`, `Section_wise_CSV_files/GSTR1/{b2b,sez,de.csv,b2cl.csv,b2cs.csv,cdnr.csv}`, state labels in `GSTR1_Excel_Workbook_Template_V2.2.xlsx`.
- Release notes identify the August 2024 B2CL threshold change, the new 40% rate and HSN B2B/B2C separation. Source templates remain older inside the current archive; version provenance refers to the enclosing V3.2.4 utility.

## Export contract

`summary.offline_export` contains official tool version, archive source/checksum, import instructions, blocked records, and section-wise CSV file contents. These are import files for the official tool; they are not portal JSON. The official tool generates JSON after the taxpayer completes and validates the entire return.

The bounded path supports reviewed single-rate domestic B2B/B2CL/B2CS sales, SEZ/deemed exports and registered credit notes. All outward records must satisfy this supported path before any CSV files are offered. Sales completeness and business registration must be confirmed. B2CS lines consolidate by place of supply and rate because separate lines with the same key can overwrite each other in the tool.

The export uses header order and labels copied from the official templates. It requires an explicit invoice value and GST rate, preserves source identity and rejects records that would require monetary rounding. Money must be exactly representable at two decimals within the supported template range. Component taxes must agree with the stated rate and place of supply. The exporter rejects unsupported sections, unknown classifications, incomplete evidence and formula-prefixed names. It does not silently export a subset or infer a GST rate from invoice totals.

The return-level `complete` and `filing_available` remain false: HSN/document summaries, amendments, advances, e-commerce supplies, unsupported credit-note treatments and other adjustments need review in the official tool. This does not prevent exporting supported invoice data once all draft outward records meet the gate.

## Section and ITC rules

Official references:

- [GSTR-1 creation manual](https://tutorial.gst.gov.in/userguide/returns/Creation_of_Outward_Supplies_Return_in_GSTR-1.htm): section labels, B2CL threshold change, credit notes, HSN and document summaries.
- [GSTR-3B FAQ](https://tutorial.gst.gov.in/userguide/returns/GSTR3B.htm): section mappings, reverse charge and signed ITC/reversal values.
- [GSTR-2B FAQ](https://tutorial.gst.gov.in/userguide/returns/FAQ_gstr2b.htm): recipient/period statement, available/unavailable ITC, and the need to assess conditions beyond statement availability.

Reconciliation compares recipient GSTIN/period first, then exact supplier GSTIN, normalized document number, document date, type, component amounts and reverse-charge flag. A statement match alone does not establish credit. Candidate credit also requires the individual recorded ITC conditions and explicit eligibility review. Partial statements, unmatched statement rows and unresolved purchase records keep final eligible credit unset. Foreign documents require an explicitly confirmed INR valuation and rate/source evidence. Import-service reverse-charge candidate credit requires tax-payment evidence and is separate from ordinary 2B matching. Import-of-goods and ISD allocation stay in an explicit special-review state.

Signed review values preserve purchase-credit and outward-credit reversals. Negative candidate values do not become a negative eligible-credit claim. Net payable remains unset because statutory utilisation order, cash-only liabilities and existing ledger balances require separate review; components are not naively subtracted.
