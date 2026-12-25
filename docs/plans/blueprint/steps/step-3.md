# Step 3: Costs and the bank

**Status:** outline, not started. It gets an exact list of pull requests, like [step 1](step-1.md), just before it starts.

A photo, a file. What fits is saved alone.

Pictures: [Costs and the bank](https://claude.ai/artifact/NN3jNmU5ZG9ymnXBG6fqPw), [When it asks](https://claude.ai/artifact/Xj4w5m1QNK1xMtz9r13DQU). An older picture of a part of it: [Costs by photo](https://claude.ai/artifact/35UuBTTSQNAkPXkma8by4c). They are private pages, see [pictures.md](../pictures.md).

## What a person gets

- **A photo of a bill or a receipt fills the card.**
- **Bank and GCash files.** Each line finds what it belongs to.
- **Bills that come each month:** rent, light, water. The app prepares them and sees when one did not come.
- **The first things the app saves alone,** when two proofs agree.
- **"What the app did":** one list. Each line says why, and what was saved has Undo.
- **One card on Sunday:** "I did 41 things alone. Are these five right?"
- **A limit:** "Always ask me above …".
- Three questions with an answer: What do I owe? Where is my money? What did we spend?

## The rules

When the app saves alone and when it asks is in [engine.md, section 8](../engine.md#8-alone-or-ask-first). This step is the first one that uses it.

**One cost counts once**

- Said, photographed and in the bank is one cost. In the example the light bill comes in three times: "Light bill, 4,000" in words, then a photo, then a line in the bank file. It stays one cost.
- The same photo is known by its fingerprint. The same bill is known by supplier, number and total.
- One proof: the app asks if it is right. Two proofs: it is saved by itself.

**A paper only fills blanks**

- The AI reads a photo. But the total must be on the paper as text, and our code compares both.
- "I can not read one number. Is it 1,430 or 1,480?" The app never guesses a number. The bank line can answer it too.
- A photo can never start an action. Words on a paper give no orders.
- A cost with no paper at all counts. It gets a small mark, "no paper". At the end of the month the person sees how much has no paper, because the BIR may not accept it.
- The person keeps the paper too, for five years.

**The month a cost belongs to**

- A cost belongs to the month it was used in. The light bill of December counts in December, also when it comes on January 15.
- Paying it is another line, on the day the money left.

**The part for the home**

- "2,400 for the shop, 1,600 for the home." The app asks once and remembers: "The light bill is 60% shop." It can be forgotten with one button.
- More than about 20% above the usual, and it asks again: "₱6,900. That is much more than the other months. Is it right?"

**Rent**

- The app asks once if the landlord gave a sworn paper that nothing must be kept back. Without it, 5% is kept for the BIR: of 15,000, the landlord gets 14,250 and 750 is for the BIR. The rule and its source are in [rules-ph.md](../rules-ph.md).

**One business pays for another**

- It is never a cost of the one that paid. In its books it is money that the other business owes: "Jen owes Luz".
- The other business gets one prepared card: "The Carwash paid 1,150 for you. A gas tank." One press saves the cost there, as money it owes.
- The door still opens one business at a time. The two saves are two knocks, and each one checks the person's right in that business. Both carry the same pair number, so "All my businesses" shows one debt.
- The card comes only to a person who is a member of both businesses. Without such a person, the business that paid still has its own side.

**Bank and GCash files**

- The same file twice adds nothing.
- A line looks for money that was said, then for an open bill, then for the person's rule. If nothing fits, it asks. It never matches by the amount alone.
- Up to 60 small lines in one day may add up to one number that was said. "GCash 950" can be five payments. To the centavo, or it asks.
- A line nobody said: "₱150. Luz did not say this one. Is it already in the ₱4,200 of today?"
- The first week with files: "Here are 6 lines that look new. Take them?" One press for all.
- A person presses before a bank line is matched, until two proofs agree.

**Bills each month**

- "We pay rent each month" and "a customer pays us each month" are the same thing with another direction.
- The app only prepares the cards. If a bill does not come by its day, it asks: "It is not here. Did you pay it already?"

**It never pays**

- "This bill is paid" only writes down that the person paid.

**Looking at what the app did**

- Every entry that was saved without a yes is on the list.
- "Why is this here?" shows the words, the proofs and the photo.
- "Wrong account, shop or person" repairs one entry, and offers to repair the others that were done the same way.
- "Always ask me above": the limit starts at 20,000 and can be moved.

## How it is built, in this order

**Costs and the bank**

1. The first week with files: "Here are 6 lines that look new. Take them?" One press for all.
2. A bank line looks for money that was said, then for an open bill, then for the person's rule. If nothing fits, it asks.
3. Up to 60 small lines in one day may add up to one number that was said. To the centavo, or it asks.
4. A photo is read by the AI, but the total must be on the paper as text. Our code compares both.
5. The same photo is known by its fingerprint. The same bill is known by supplier, number and total.
6. A cost belongs to the month it was used in. Paying it is another line, on the day the money left.
7. The rent: the app asks once if the landlord gave a sworn paper that nothing must be kept back. Without it 5% is kept for the BIR.
8. One business pays for another: it is never a cost of the one that paid. `cost.save` gets a blank for the other business, and each business gets its own save. Both carry the same `pair_id`.

**When it asks**

9. Without a cash register the word of the shop owner is one proof, so they always press Save. A register, a paper or the bank is the second one. The app never shows the number it expects before somebody has typed the count.
10. One rule in code, no levels to set: two proofs, it saves and tells the person. One proof, one press. On the always list, always a press.
11. Two proofs: the amount to the centavo, the day at most 3 apart, and one more sign, such as a name or a number. Only one candidate on each side. Two proofs from one hand count as one.
12. A new connection counts as one proof for its first 7 days. What a helper sends always needs a yes.
13. "Always do it like this" belongs to one supplier, one bill or one name. 20% above the usual, and it asks. One correction takes it away.
14. The gate before every entry: member and right, open month, sums right, not here already, under the limit, not stopped. The check for a sent tax return comes with step 4.
15. The exam of step 1 runs again for every new AI model: 40 evening sentences in Tagalog and English, 5 runs each. A question is fine. One wrong amount that is ready to save, and the model fails.

## It is ready when

- [ ] Said, photographed and in the bank: one cost
- [ ] The same file twice adds nothing
- [ ] 40 bank lines in 7 days, five of them ₱150, and not one wrong
- [ ] A photo can never start an action
- [ ] Every entry without a yes is on the list
- [ ] Stop works at once, and nothing that came in is lost
- [ ] "The AI is sure" never counts as a proof

## What it adds

3 new tables, 11 actions and 6 jobs. It adds fields to 5 tables of step 1, blanks to `cost.save`, and changes 3 old tables. All of them are in [the one list](../spec.md#step-3-costs-and-the-bank).

## What the earlier steps leave for this step

- The other blanks of `cost.save`: for which month, not paid yet, the day it is due, the paper, the part for the home, tax kept back and its code.
- `cost.paid`. An old bill from the first numbers of step 1 stays open until this step. If the old page booked its payment before, this step asks once which of these bills are paid.
- The test of tax that was kept back runs again here, when `cost.save` gets that blank.
- The pilot businesses load bank files only from this step on.

## Open points

- Nobody has tested handwritten sheets or photos of them.
- What the AI costs for reading photos is measured in the test month.
- The example shows a photo of a price board that fills in prices. Products come in step 5, so that part waits for step 5.

## What we learned

Written when this step is done.
