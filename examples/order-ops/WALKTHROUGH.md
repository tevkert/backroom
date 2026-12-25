# Order Operations: the walkthrough

Three flows through the showcase, as four people and one agent see them. Reset the app first
(see [the README](README.md#reset)), then sign in with password `password` as the person each
step names. Each step uses its own seeded record, so the flows run in any order.

| Person | Email | Role |
| :--- | :--- | :--- |
| Ada | `ada@example.com` | admin |
| Ben | `ben@example.com` | sales |
| Sam | `sam@example.com` | supervisor |
| Dina | `dina@example.com` | dispatcher |

The browser check (`browser/check.mjs`) runs these numbered steps in Chromium and records them,
one video per person, with each step's heading as its caption. A heading here is a caption
there: keep the numbers when you edit one.

## Flow 1: compose an order

### 1. Ada puts the hand truck on sale

Products → `OPS-008` (Hand truck) → Edit. The Pricing group beside the Inventory panel is the
showcase's own element. Type `10` in "% off": it works out the sale price (189.00 less 10 %
is 170.10) and fills the sale price backroom saves. Set "Sale ends on" to `2099-12-31`: a sale
price holds until its end date, and without one it never applies. Save changes. An order for
one hand truck now totals 170.10.

### 2. Ben composes an order for a pallet jack

Orders → New. Product, quantity and warehouse are the composer's (a React element), the rest of
the form is backroom's. Search "Pallet", pick Pallet jack (`OPS-001`, no sale price), quantity
`80`, warehouse Amsterdam hub, customer "North Logistics", and attach
`samples/delivery-note-OP-1006.png` as the delivery note. The estimate is the base price times
the quantity, before any sale price: the server works out the stored total.

### 3. The server refuses quantity 80

Create. An order takes at most 50 of a product: the server answers on Quantity, and the
composer lists "Problems: Quantity" and puts the cursor in its quantity input.

### 4. Ben saves the order

Quantity `2`, Create. The order is `OP-1016`, pending, total 698.00 from the stored price, with
the delivery note attached.

## Flow 2: dispatch from the board

### 5. Dina drags OP-1003 to Confirmed

Orders opens as a board; the Board / Table switch above it shows the same page as backroom's
table, at the same URL. Drag `OP-1003` from Pending to Confirmed and confirm. The card moves
once backroom reads the page again.

### 6. Dina dispatches OP-1004 from the keyboard

Tab to `OP-1004`'s Dispatch button and press Enter, then "Request approval". A dispatcher's
dispatch waits for a supervisor: the board lists "Waiting for approval: OP-1004" and the card
stays in Confirmed.

### 7. A stale card: Sam changed OP-1005 first

Sam edits `OP-1005`'s notes while Dina's board is open. Dina drags `OP-1005` to Dispatched: the
move carries the version her page read, the server refuses it as stale, the board says
"Not moved (stale): OP-1005" and reads the page again.

## Flow 3: review and approve

### 8. Dina asks to dispatch OP-1006 from its review

Open `OP-1006`. The record page is the showcase's review. Dina can't read delivery notes, so it
says "No delivery note you can open." Dispatch → "Request approval": "1 request waits."

### 9. Sam approves the dispatch

Sam opens Approvals, picks the dispatch of `OP-1006` and chooses "Approve and run". The order is
dispatched, and its audit names Sam as the approver.

### 10. Ada sees the delivery note

Ada opens `OP-1006`: the review shows the private delivery note, served by backroom's file route
under its own sandbox policy.

### 11. The agent works on OP-1007

A dispatcher's token for `agent:ops-assistant`, used through the `backroom` CLI: it saves a note
on `OP-1007`, is refused when it writes the status or the quantity (each refusal names the
field, and both are in the audit), and its dispatch waits for approval until Sam approves it.

```shell
cargo run -- backroom:token agent:ops-assistant --role dispatcher
export BACKROOM_URL=http://127.0.0.1:8000 BACKROOM_TOKEN=<the token>
backroom update orders <id of OP-1007> --data '{"notes":"Dock 4 after 14:00"}'
backroom update orders <id of OP-1007> --data '{"status":"dispatched"}'   # refused: exit 3
backroom run orders dispatch --target <id of OP-1007>                     # waits: exit 6
```

## Also worth trying

These use their own records too; the Rust tests and the SPA suite cover them, the browser check
doesn't.

- `OP-1001`: edit it in the composer, Preview, save.
- `OP-1002`: open it in two sessions and save both: the second save is an edit conflict.
- `OP-1008`: two line items in backroom's inline editor below the composer; the total counts
  them.
- "Use standard fields for Order" on any order form returns to backroom's own controls with
  what you typed.
