//! BD-58: a customer marked "plain" gets quotations, order confirmations and share texts with
//! no Medina name, logo, site or contacts. When the customer cannot be read, documents are
//! plain: printing plain for a branded customer is harmless, the reverse is not.

import { useCustomer } from "../customers/api";

export function usePlainDocuments(customerId: string): { pending: boolean; plain: boolean } {
  const customer = useCustomer(customerId);
  return {
    pending: customer.isPending,
    plain: customer.data ? customer.data.document_style === "plain" : true,
  };
}
