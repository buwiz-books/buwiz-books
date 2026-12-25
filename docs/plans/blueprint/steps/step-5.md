# Step 5: Goods and other programs

**Status:** outline, not started. It gets an exact list of pull requests, like [step 1](step-1.md), just before it starts.

The shelf moves with each sale. Customers get their bills.

Pictures: [Goods and other programs](https://claude.ai/artifact/Gfar3Te6Lx7fkEdGsr7qSt). Older pictures of parts of it: [Products](https://claude.ai/artifact/AxUThQbJzeuJyJ8EwNj3BT), [Stock](https://claude.ai/artifact/RB76SzJKQHYY1qrT8ZSa9q), [Sales from other programs](https://claude.ai/artifact/LGxdUAnJw2vSxrqujJYouS), [Who owes me](https://claude.ai/artifact/8nJKkUG5BURKpT3FqdKe12). They are private pages, see [pictures.md](../pictures.md).

## What a person gets

- **A list of what the business sells,** with sizes, colours and prices.
- **A shelf that is counted.** Each sale that names a thing takes it down, each bill puts it up.
- **Sales from other programs.** Any cash register or online shop can send its sales to its own address.
- **Bills for customers,** also every month.
- **A count of five things,** once a month.

## The rules

**Products**

- One list for four kinds: **goods** (counted), a **service** (not counted), a **dish** (not counted, recipes come later), a **plan** (paid every month, not counted). So a wash never runs out, and a shampoo does.
- Up to 3 differences, such as size and colour, and up to 200 kinds for one thing. Each kind has its own price, its own code and its own count.
- A pack: one case is 24 bottles.
- A new price counts from a day on. Old sales keep the old price. A price without a day starts today.
- The list can be filled by a photo of the price board, or by one sentence.
- The list is never asked for on the first day, and a thing needs no picture.
- When a thing gets a new difference later, nothing is lost. The app asks for a new count of the old kinds.
- "These two are the same" is always one press.

**Stock**

- What is left = the last count + everything after it. No number is stored that can become wrong.
- A sale that names the thing takes it down **exactly**. A day total takes it down **about**, by the usual share: how long does one sack last? Without an answer the app says **not known yet**, until the second count.
- Every bill puts it up. The same goods on two papers count once.
- A count always wins. The person types first, then the app shows its own number.
- The app asks for a count once a month: five things, the ones that moved most, on the last evening.
- Never below zero. "The shelf says 0. The sale still counts. Please count the shelf."
- "Tell me when it is under 6" makes one question.
- The app never says "stolen". "Something happened to it" takes a reason.
- One line a month goes into the books. A simple list for December 31 is there to copy. It is not the BIR's own file yet.

**Sales from other programs**

- Each cash register or online shop gets its own address and its own secret key. The address and its secret decide which business it is, never the message. The key is shown once.
- Five messages: a sale, money back, a changed sale, a day total, and a count ("there are 14 now"). A count always waits for a press.
- A message is saved first and counted after. The same number and version counts once. A higher version replaces the old one. A register that was off for three days sends everything, each sale on its own day.
- First Test, then On. On needs a press, Stop never does. In its first seven days, the sales of a new program are checked on the evening card. After that they count by themselves.
- A shop day has one source for its total: the register or the evening. The other one is only the second proof. The register is right for the sales, and the count is right for the cash. The difference is one question. The two are never added together.
- A name the app does not know: the money counts at once, the shelf waits, one question asks. If more than half of a day is unknown, the whole day waits: "Is this the right register?"
- "Undo this day" and "Stop" are one press each.
- Phone numbers and e-mails of customers are thrown away.
- A file with sales takes the same road. It shows first what it would do.
- The other way round, the app tells other programs: a sale was saved, a count changed, something is low. Never names, phones or debts.
- No cash register is built. One that prints invoices needs an approval of the BIR, and a permit for each machine.

**Bills for customers**

- "Make a bill" is always one press. It is not a BIR invoice: the person writes that one in the booklet and types its number.
- A bill is a sale with a last day. When the customer pays, it is not a new sale.
- 29,400 came for a bill of 30,000, and 600 was kept for the BIR. The new sale is 0, because the bill was the sale. The customer still owes one paper, the 2307. With it, the business pays 600 less income tax.
- Each monthly plan has one home: the app makes the bill, or the billing page of the business sends the sale. Never both.
- Monthly bills are made ready on day 1, and wait for one press. A bill can not be made twice.
- The app writes a reminder. The person sends it from their own phone.
- "They will never pay" is always a press.

**Money back**

- Money back is not Undo. Undo repairs a mistake on its own day. Money back is a new thing on the day it is paid. The old sale stays to be seen. Goods that can be sold again go back on the shelf. A wash can not.

## How it is built, in this order

1. First goods without sizes: name, price, count. Then sizes and colours. Then packs. Recipes come last, on the same table.
2. What is left = the last count + everything after it. No number is stored that can become wrong.
3. One address for each program: `POST /in/{id}`. The secret signs the text and the time. The address and its secret decide which business it is.
4. A sale from outside: number, version, time, lines, total, how it was paid. The same number and version counts once. A higher version replaces the old one.
5. A shop day has one source for the total: the register or the evening. The other one is only the second proof.
6. An unknown name keeps its money at once. Only the shelf waits for an answer.
7. Money back is not Undo. Undo repairs a mistake on its own day. Money back is a new thing on the day it is paid.

## It is ready when

- [ ] A sale sent five times counts once
- [ ] A register that was off for three days sends all, each on its own day
- [ ] The shelf never goes below zero, it asks for a count
- [ ] The evening and the register do not count the same sale twice

## What it adds

10 new tables, 18 actions and 3 jobs. It adds fields to 3 tables of step 1 and to 1 table of step 3. All of them are in [the one list](../spec.md#step-5-goods-and-other-programs).

## What the earlier steps leave for this step

- Messages from other programs. Their addresses, one for each program, come with this step.
- How often a message to another program is tried again, and how long it waits in between.
- The price board on a photo, from step 3: now it can fill in prices.

## After the first full month

- **Recipes.** A dish takes its rice and meat. They use the table that packs use.
- **Ready links** for Loyverse first, then Shopify and WooCommerce.

## Open points

- If "about" is good enough for rice and gas. It is measured in the test month. If it is off by more than a quarter, that thing shows only counts.
- The yearly stock list for the BIR has its own file form. The simple list of this step is not that file.

## What we learned

Written when this step is done.
