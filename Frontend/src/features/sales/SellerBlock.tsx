//! The seller block on a branded document (BD-58; plan `finance` phase 7.8): the organization's
//! name, its logo, registered address and contacts, and the issuing site. Plain documents never
//! render it.

import { contactLine, useDocumentDetails } from "./documentDetails";

export function SellerBlock({ name, site }: { name: string; site: string }) {
  const details = useDocumentDetails();
  const d = details.data;
  const contacts = contactLine(d);
  return (
    <div data-testid="print-seller" className="flex items-start gap-3">
      {d?.logo && <img src={d.logo} alt="" className="h-12 w-auto max-w-32 object-contain" />}
      <div>
        <p className="text-lg font-extrabold">{name}</p>
        {d?.registered_address && <p className="text-sm">{d.registered_address}</p>}
        {contacts && <p className="text-sm">{contacts}</p>}
        <p className="text-sm text-ink-muted">{site}</p>
      </div>
    </div>
  );
}
