# Step 6: Make your own

**Status:** outline, not started. It gets an exact list of pull requests, like [step 1](step-1.md), just before it starts.

Say a whole wish, try it, turn it on. Also for somebody else.

Pictures: [Make your own](https://claude.ai/artifact/UPbCm5fk7oDGmcaK5z48EM). It is a private page, see [pictures.md](../pictures.md).

A person can make and change pages and workflows from step 2 on, one piece at a time. This step adds the one place where a whole wish in one sentence becomes a workflow or a page. It is a chat too.

## What a person gets

- **Say it.** "Every evening at 9, tell me what each shop sold."
- **See the plan.** The app shows the steps it made from the sentence, and marks every part that it added by itself: "I added this myself".
- **Try it.** "With the numbers of yesterday it would say: …" Nothing is saved, sent or told.
- **Turn it on.** One press. "It runs tonight at 9."
- **A page for somebody else, from one sentence.** "Make a page for Luz. One big number." Luz gets one question: yes or no.

## The example

| The wish | What the app makes of it |
|---|---|
| "Every evening at 9, tell me what each shop sold." | Every evening at 9. What each shop sold. Not when a shop is closed. Say it when a number is missing. |
| "Every Monday, tell me what to buy." | Look at the shelf. Write the list. Only what runs out in seven days. |
| "Make a page for Luz. One big number." | Only the Carwash. Sold today, very big. One button: Close the day. Luz does not see the other shops. |

## The rules

- **The AI writes a plan from the list of actions, never code.** A plan is at most eight steps in a row, or one page.
- **Our code checks the plan:** does each action exist, are the blanks right, may this person do it.
- **"I added this myself"** comes from comparing the plan with the words of the person. Every part needs a place in the sentence.
- **"Try it"** runs the plan on the last days, with a door that only prepares.
- **Some wishes are refused.** The door says no, not the AI. The app says why, and what it can do instead:

| The wish | The answer |
|---|---|
| "Send my taxes every month by itself." | Not alone. It makes them ready and reminds. The taxpayer presses. |
| "Pay Jen ₱5,000 every Friday." | It never moves money. It reminds on Friday, and writes it down after it was paid. |
| "Show Dado how much we earn." | Not from here. Only the owner of the business decides who may see money, on the page of that person. |

- A plan that pays, sends a return, deletes, or lets somebody look can not be turned on.
- A wish the app can not do is written on a list for the builders. That list decides what is built next.

## How it is built, in this order

1. The AI writes a plan from the list of actions, never code. A plan is at most eight steps in a row, or one page.
2. Our code checks the plan: does each action exist, are the blanks right, may this person do it.
3. "I added this myself" comes from comparing the plan with the words of the person. Every part needs a place in the sentence.
4. "Try it" runs the plan on the last days with a door that only prepares.
5. A plan that pays, sends a return, deletes, or lets somebody look can not be turned on. The door says no, not the AI.
6. A wish the app can not do is written on a list for the builders. That list decides what is built next.

## It is ready when

- [ ] 30 wishes in Tagalog and English: right, or one good question
- [ ] What it added is always shown
- [ ] Trying never saves, sends or tells
- [ ] The three refused wishes stay refused, however they are asked

## What it adds

No new table, no new action and no new job. This step only puts the other blocks together. The actions it uses, `page.make`, `routine.make`, `routine.try` and `routine.switch`, come with step 2. See [the one list](../spec.md#step-6-make-your-own).

## After this step

One full month with all pilot businesses, with the paper notebooks next to it. Then the ten checks in [blueprint.md](../blueprint.md#8-when-it-is-solid).

## What we learned

Written when this step is done.
