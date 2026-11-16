From your notes, the main challenge is that Pharmacore holds part of the operation, while calls, WhatsApp, paper documents and Excel connect the remaining steps. The new system should bring those steps into one connected workflow.

Here is how I would structure the requirements and the proposed system.
1. How Medina operates today
Area	Current workflow	What the new system needs to connect
Telesales	Customers call agents to ask about specific medicines, availability and prices.	Product search, customer pricing, stock availability and order capture.
Customer pricing	Different customers receive different margins or prices.	Controlled pricing rules with clear approval for exceptions.
Procurement	Staff compare several suppliers, often through calls, email and WhatsApp.	Supplier quotations, agreed prices, purchase orders and delivery commitments.
Receiving	Staff inspect medicines and confirm invoice prices against the procurement agreement before accepting goods.	Purchase order, receipt, supplier invoice and supporting documents.
Warehouse and branches	Main warehouse buys stock and replenishes branches using Medina’s transport.	Branch requests, allocation, dispatch, goods in transit and receipt confirmation.
Branch pricing	Main supplies branches at a stated 2% margin; branches sell at a stated 10% margin.	Explicit internal pricing and branch selling rules.
Accounts	Staff post invoices, payments and statements, then reconcile them, including M-Pesa.	Receivables, payables, payment allocation and reconciliation.
Stock control	Stocktakes reveal differences that require investigation across several processes.	Stocktake sheets, variance investigation, approvals and adjustments.
Planning	Branch forecasts and stock analysis rely partly on Excel.	Consolidated demand, replenishment recommendations and purchasing forecasts.


The system should preserve the useful checks Medina already performs while making those checks easier to enforce and trace.
2. Start with a reliable medicine catalogue
This is foundational. If product names are inconsistent, sales, procurement, forecasting and stocktakes will all inherit the confusion.

Each sellable product should have a distinct identity, including:
- Brand name and generic ingredient or ingredients.
- Strength and dosage form.
- Manufacturer.
- Pack size and permitted selling units.
- Barcode and existing Pharmacore product code.
- Supplier product references.
- Common aliases, abbreviations and spelling variations.
A request for a particular brand should return that exact brand first. Other brands or related products can appear separately, clearly labelled for staff review.

The system must distinguish between finding the requested product and suggesting another product. It should never silently substitute a different brand, strength, formulation or pack size.

Intelligent search would help agents handle spelling mistakes and unfamiliar names, but confirmed product records should determine what is actually sold.
3. Give telesales one complete order screen
When a customer calls, the agent should be able to identify the customer and see:
Information	Purpose
Exact product and pack	Prevent selection mistakes.
Available stock by location	Establish where the order can be fulfilled.
Reserved stock	Prevent promising stock already committed elsewhere.
Customer-specific price	Apply the correct commercial agreement.
Account balance and credit status	Support the order approval decision.
Customer’s preferred branch	Choose collection or delivery arrangements.
Incoming stock and expected arrival	Explain availability when stock is insufficient.


Once the order is confirmed, the system should reserve stock and create the relevant fulfilment tasks.

For the Mombasa example, an order taken at main should retain its connection to the customer while warehouse staff arrange transport to the selected branch. The receiving branch should see what is coming and which customer order it serves.

Customer orders routed through branches and general branch replenishment need separate workflows, even when they share the same vehicle.
4. Connect procurement to the agreement made with the supplier
Medina’s supplier comparison process should become a recorded purchasing workflow:

Purchase requirement → supplier quotations → supplier selection → approved local purchase order → goods receipt → supplier invoice → payment.

For each quotation, capture the supplier, contact person, exact product, quantity, unit price, pack size, availability, delivery date and relevant commercial terms.

The cheapest quoted price alone may not identify the best offer. Staff also need to compare the same pack sizes, delivery timing, available quantities and remaining shelf life.

Calls and WhatsApp can continue to support fast communication. The important change is that the agreed purchase terms must be recorded against the purchase order, with supporting messages or documents attached where useful.

Supplier records should support several contacts—for example, telesales, accounts and dispatch—with a primary contact for each purpose.
5. Make receiving a controlled checkpoint
The receiving screen should bring together three records:
Record	What staff verify
Purchase order	What Medina agreed to buy and at what price.
Goods received	What physically arrived, including quantities, batches, expiry dates and condition.
Supplier invoice	What the supplier is charging.


A difference should create an exception requiring a recorded decision: accept an approved change, receive part of the shipment, hold disputed goods or reject the delivery.

The system should distinguish entering a supplier invoice from approving or posting it to accounts. Recording a document should not automatically mean its quantities and prices have been accepted.

Attach the delivery note or invoice image directly to the receipt. Then sales and branch staff can see that goods have arrived and whether they are available for sale, without relying on a WhatsApp photograph alone.
6. Track stock across warehouse, transport and branches
Every stock movement should have a source, destination, quantity, batch where applicable, responsible user and status.

For branch replenishment:

Branch request → approval/allocation → picking → dispatch → in transit → branch receipt.

Dispatch should move goods into an identifiable in-transit position. Branch confirmation should establish what actually arrived, with shortages or damage recorded for investigation.

Replenishment recommendations should consider:
- Branch sales history and recent demand.
- Current usable stock.
- Existing reservations and outstanding orders.
- Stock already in transit.
- Supplier lead times.
- Minimum stock and safety stock.
- Expiry exposure and unusual demand.
Purchasing forecasts should consolidate those branch needs and account for warehouse stock and open purchase orders, so Medina does not buy the same requirement twice.
7. Define pricing before implementing the percentages
The stated 2% and 10% need clarification because markup and gross margin produce different prices.

For a product costing KES 100:
Rule	Selling price
10% markup on cost	KES 110.00
10% gross margin on selling price	KES 111.11


The pricing engine should support internal branch prices, customer agreements, default selling rules, minimum permitted prices and approved overrides.

It should also retain the cost and pricing basis used for each transaction, so later price changes do not alter historical profit reports.

Whether branch supplies are internal transfers, internal commercial charges or sales between separate entities depends on Medina’s legal and accounting structure. That needs confirmation before designing the accounting entries.
8. Treat stock variances as investigations
Your list of variance causes is especially valuable because it shows that a discrepancy is often a missing business transaction.
Variance cause	Required investigation or correction
Supplier invoice or receipt unposted	Find the missing receipt or accounting entry.
Supplier return incomplete	Complete and link the return and credit process.
Customer not supplied	Check reservations, picking, dispatch and collection status.
Product interchange or naming confusion	Check product selection, units and catalogue mapping.
Unrecorded breakage	Record an approved damage transaction.
Suspected theft	Investigate stock movements and access history.
Expired stock	Record expiry removal and approved write-off.


Stocktakes should support numbered sheets, defined locations, assigned counters, a stock position at the count cutoff, recounts and approved adjustments.

The system should help resolve the cause before posting an adjustment. Otherwise, the same operational problem will keep producing variances.
9. Separate physical stock rotation from accounting valuation
Medina currently performs FIFO manually. The new design should explicitly distinguish:
- Picking priority: which batch staff should physically supply.
- Valuation method: how accounts calculate stock cost and cost of sales.
For medicines with expiry dates, the system can recommend earlier-expiring eligible batches first and flag exceptions for review. The accounting valuation policy should be agreed separately.

Batch reporting should connect purchases, receipts, suppliers, dates, locations, movements and remaining quantities. That supports expiry analysis and investigation.
10. Build one shared platform with a clear migration path
My starting recommendation is one centrally managed platform with branch-level access and permissions, subject to checking connectivity at every location.

That gives Medina a shared product catalogue, consistent pricing, consolidated reporting and visibility of stock across branches. If connectivity is unreliable, offline capability needs a deliberate design, particularly for stock reservations, invoice numbering and synchronisation.

Pharmacore’s role also needs an explicit decision:
- Transition: retain it temporarily while selected workflows move to the new system.
- Long-term integration: keep specific functions in Pharmacore and integrate them.
- Replacement: migrate the required data and retire it after reconciliation.
Avoid prolonged duplicate entry. During any transition, each type of record needs one clearly designated authoritative system.
11. Deliver it in operational phases
Phase	Scope
Discovery and data preparation	Observe actual work, inspect documents, confirm rules and assess Pharmacore data access.
Purchasing and inventory foundation	Catalogue, suppliers, quotations, purchase orders, receiving, batches and stock movements.
Telesales and branch fulfilment	Customer pricing, reservations, orders, replenishment, transport and branch receipts.
Accounts and reconciliation	Supplier balances, customer balances, payments, M-Pesa and statements.
Planning and optimisation	Forecasting, expiry management, supplier performance and profitability analysis.


Pilot the complete purchasing-to-sale flow at main and one branch before rolling it out across the network.

The key discovery questions are now concrete: what “margin” means in their pricing, whether branches share one legal entity, how customer orders differ from replenishment, how reliable branch connectivity is, and what Pharmacore can export or integrate.

This should be designed as Medina’s connected operating system, with medicine identification and transaction traceability at its core. Forecasting and intelligent search will become much more useful once purchasing, receiving, selling and branch movements produce reliable shared data.