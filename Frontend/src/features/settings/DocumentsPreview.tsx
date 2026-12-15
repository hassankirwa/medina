//! A live preview of a branded purchase order's first lines with the given document details
//! (plan purchase-order-documents E.3): what the PDF and the document screens will look like.

import {
  BRAND_FILL,
  BRAND_TITLE,
  BrandBand,
  BrandedArticle,
  STRIPED_ROW,
} from "../documents/Branded";
import { contactLine, type DocumentDetails } from "../sales/documentDetails";

const SAMPLE_LINES = [
  ["1", "Synthamox 500 mg capsule", "box", "20", "1,250.00", "25,000.00"],
  ["2", "Paratestamol 500 mg tablet", "box", "30", "480.00", "14,400.00"],
  ["3", "Synthetic Syringe 5 ml", "box", "10", "2,100.00", "21,000.00"],
];

export function DocumentsPreview({ name, value }: { name: string; value: DocumentDetails }) {
  return (
    <figure className="flex flex-col gap-2">
      <figcaption className="text-sm font-semibold">Preview: a purchase order</figcaption>
      <div className="overflow-x-auto rounded-control border border-line bg-white shadow-sm">
        <BrandedArticle
          aria-label="Document preview"
          className="min-w-[34rem] p-5 text-ink"
          color={value.brand_color}
          logo={value.logo}
          watermark={value.watermark}
        >
          <div data-testid="documents-preview">
            <BrandBand
              name={name}
              logo={value.logo}
              lines={[value.registered_address, contactLine(value)]}
            />
            <div className="flex justify-between gap-4 py-4">
              <p className="text-xs text-ink-muted">Supplier: Synthetic Supplies Ltd (sample)</p>
              <div className="text-right">
                <p className={`text-xl font-extrabold tracking-tight ${BRAND_TITLE}`}>
                  PURCHASE ORDER
                </p>
                <p className="text-sm font-semibold">PO-00001</p>
              </div>
            </div>
            <table className="w-full border-collapse text-xs">
              <thead className={`text-left font-semibold ${BRAND_FILL}`}>
                <tr>
                  <th scope="col" className="py-1.5 pr-2 pl-2">
                    #
                  </th>
                  <th scope="col" className="py-1.5 pr-2">
                    Item
                  </th>
                  <th scope="col" className="py-1.5 pr-2">
                    Unit
                  </th>
                  <th scope="col" className="py-1.5 pr-2 text-right">
                    Qty
                  </th>
                  <th scope="col" className="py-1.5 pr-2 text-right">
                    Unit price
                  </th>
                  <th scope="col" className="py-1.5 pr-2 text-right">
                    Line total
                  </th>
                </tr>
              </thead>
              <tbody>
                {SAMPLE_LINES.map(([no, item, unit, qty, price, total]) => (
                  <tr key={no} className={STRIPED_ROW}>
                    <td className="py-1.5 pr-2 pl-2">{no}</td>
                    <td className="py-1.5 pr-2">{item}</td>
                    <td className="py-1.5 pr-2">{unit}</td>
                    <td className="py-1.5 pr-2 text-right tabular-nums">{qty}</td>
                    <td className="py-1.5 pr-2 text-right tabular-nums">{price}</td>
                    <td className="py-1.5 pr-2 text-right tabular-nums">{total}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            <div className="mt-3 flex justify-end">
              <p className={`rounded-control px-3 py-1 text-sm font-bold ${BRAND_FILL}`}>
                Total (excl. VAT) KES 60,400.00
              </p>
            </div>
          </div>
        </BrandedArticle>
      </div>
    </figure>
  );
}
