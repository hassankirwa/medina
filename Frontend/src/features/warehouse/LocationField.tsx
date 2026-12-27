//! A location field for one site: scan a bin label (the scanner types the code and presses
//! Enter) or type it; the code is looked up and the location's name shows under the field.

import { useState } from "react";
import { TextField } from "../../components/Form";
import { useLookupLocation, type LocationLookup } from "../settings/locations/api";
import { beep } from "./scanApi";

export function LocationField({
  label,
  site,
  value,
  onChange,
}: {
  label: string;
  site: string;
  value: LocationLookup | null;
  onChange: (l: LocationLookup | null) => void;
}) {
  const [code, setCode] = useState("");
  const lookup = useLookupLocation();
  const find = () => {
    const c = code.trim();
    if (!c) return;
    lookup.mutate(c, {
      onSuccess: (l) => {
        if (l.location.branch_id !== site) {
          beep(false);
          onChange(null);
          return;
        }
        onChange(l);
        setCode(l.location.code);
      },
      onError: () => {
        beep(false);
        onChange(null);
      },
    });
  };
  const elsewhere = lookup.data && lookup.data.location.branch_id !== site;
  return (
    <div onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), find())}>
      <TextField
        label={label}
        value={code}
        onChange={(v) => {
          setCode(v);
          if (value) onChange(null);
        }}
        placeholder="Scan the bin label"
        error={
          elsewhere
            ? "That location belongs to another site"
            : lookup.error
              ? "No location has that code"
              : undefined
        }
        hint={value ? `✓ ${value.location.name}` : "Scan, then Enter"}
      />
    </div>
  );
}
