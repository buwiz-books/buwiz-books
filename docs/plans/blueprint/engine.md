# The engine

How the four blocks work, and the rules that nobody can talk the app out of. The exact names of all tables, actions and jobs are in [spec.md](spec.md). Nothing here is built yet.

## 1. The idea, in the owner's words

| The owner said | In this plan |
|---|---|
| TMP | An action with named blanks, each of a fixed kind. TMP is the name in today's code (`src/assistant/tmp.rs`). |
| tokens | Blanks |
| guided chat | The app asks for one blank at a time |
| gen-ui with no guided chat | One card with all the blanks. The same action and the same blanks. |
| quick action | A button with its blanks filled already: "Make it a button" |
| custom chat session | A session: a page with chosen buttons, its own chat and its own access |
| harness | The loop: hear, pick the action, fill the blanks, knock at the door, show the card |
| routines, jobs, crons | "Runs by itself": fixed jobs, and workflows that people make |
| codemode | Looking only. A question may look things up, up to four times in a row, and it saves nothing. A plan that the AI writes is a list of actions, never code. |
| everything automatic | The one rule in section 8: two proofs, and it saves alone |
| not rigid | People make their own pages, buttons and workflows. Only the door is fixed. |

## 2. The door

Everything that changes the books or a thing of a business goes through one door: a chat, a card, a button, a workflow, another program. Each one fills the blanks of an action and knocks. A person's own settings, such as the language and the phones, and the settings pages of today keep their own addresses.

The door checks, in this order:

1. **Who is it?** The member and the role are held until the save ends.
2. **May they do this?** The right of the person, always. On a session with a lock, also the list of that session.
3. **Does every blank have the right form?**
4. **Did it come before?** First the repeat key, then "the same thing again?".
5. **Is the month open?**
6. **Alone, or ask first?** See section 8.

Then the work, the entry in the journal and the receipt are **one save**: one database transaction. No mail, no push message and no AI call happens inside it.

- **One address:** `POST /w/{slug}/act`, with the action, its version, a repeat key and the blanks.
- **Look first, then save.** The call has a field `save`. With false, the door runs the checks and the sum, writes nothing, and answers with the lines and a hash of what was seen. With true, the page sends that hash back. When the numbers changed in between, the door asks.
- **The phone makes the repeat key before it sends.** A second press after a lost connection books nothing.
- **The answers of the door:** ready, done, already done, already taken back, needs a blank, a question, refused. All except "done" write nothing.
- **What the door wrote, only the door changes.** An old page shows such an entry with one line: "Saved with a card. Change it there."
- **The door checks more as the steps come:** not stopped, from step 2. The sums are right and the amount is under the person's limit, from step 3. No sent tax return for that day, from step 4.

## 3. Actions and blanks

An action is one thing the app can do. It has a name such as `day.close`, a version, its words in English and Tagalog, its blanks, an effect, and who may do it.

**Four effects.** It only shows (`look`). It changes a setting (`set`). It writes in the books (`book`). It goes out (`send`).

**Three ways to fill the blanks.** The books get the same entry each time.

1. The app asks one by one. This is the guided chat.
2. One card with all the blanks, and no talking.
3. Without a person: a workflow, a paper together with the bank, another program.

**Thirteen kinds of blanks.** Each kind has one check. "1,500" and "1500" are the same money. "1,50" is refused.

| Kind | When |
|---|---|
| Account, From when to when, Choice, Yes or no | Work today |
| Money, Number, Day, Words, Shop, Person, Money place, Record | Step 1 |
| Thing or paper | Steps 3 and 5 |

A Record is something the app made itself, named by its number: a receipt for Undo, a question for an answer, later a page or a workflow.

- The list of actions is data in the code. An action without its function does not compile.
- When the door stands, a new action is quick to add. Each one comes when a real day needs it.
- Of the 19 operations of today, 14 only look and 5 write. The 14 become actions behind the door in step 2, with the cards. The 5 are never turned on: actions of the door take their place.

## 4. Numbers

The AI never writes a number.

- Our own code cuts a message into its numbers and words first. The AI may only point: "the second number goes to paid out". Each number is used once.
- A number that was not in the sentence refuses the whole answer.
- A number that is left over is one question: "I heard 90. Where does it go?" While one number is open, Save stays closed. The app never guesses.
- The answer of the AI has no field for an amount, a sum or free text.
- Plain code does every sum. Money is never a float.

[Step 1, pull request 12](steps/step-1.md#12-cut-the-numbers-check-the-answer-40-sentences) says which forms of a number the code reads alone, which it asks about, and which are not money.

## 5. Cards

- **Four cards are always the same:** Save, a question, Saved with Undo, What the app did.
- **For everything that only looks, the AI builds the card** from eight small parts: Number, List, Bars, Line, Steps, Photo, Your words, Button. Up to five parts in one card. A number in a card always points to an action, and our code puts the number in.
- **Strict when it saves:** one plan, one card, one press.
- **What is saved for a card:** the action, its version, the blanks, the parts, a title, wide or not. Blanks stay words, such as "this month". So the card stays and the number is new each day. No picture and no number is saved, and never the raw text of the drawing library.
- **The look changes, the number does not.** The same answer can be one number, a list, bars or words.
- **Three buttons under each good card:**
  - *Keep this*: it stays on the person's page, with new numbers each day.
  - *Make it a button*: the blanks are filled already, one press is enough.
  - *Do this every …*: it comes by itself, on a day and an hour.
- A page runs as the person who looks at it. Each card stops after 3 seconds and says so.
- A question such as "Why was this week weaker?" may look up to four times. It saves nothing.
- The ten cards of today become these parts.
- Every text on a card is in English and Tagalog. The database keeps the name of a text, not the finished text.

## 6. Sessions

A session is a page with a name, a job, its buttons, its cards, its own chat, its shop, and who may see what. It is one row in `pages`.

- **Ready-made sessions:** Closing time and All my businesses are fixed pages in step 1, and become sessions in step 2. Then come Inbox and Who owes me (step 2), Costs and papers (step 3), Taxes (step 4) and Make your own (step 6). People use them, change them, or make their own. A ready-made page gets better with the app only if the person never changed theirs.
- **For the person themself a page is a shortcut.** The AI looks in the list of the page first, then in everything the person may do. Other things still work from it.
- **For a helper and for another program a page is a wall.** Only the buttons of the page work. The lock, "Only these buttons", can be put on any page.
- **Two checks in the door:** the right of the person, always. The list of the page, when the lock is on.
- **A page remembers only taste:** order, words, hour. Facts live once, in `learned_answers`.
- **Every change of a page can be taken back:** "Put it back".
- Making or changing one's own page is free. A page for somebody else, new or changed, is a question to them, and only the owner or an admin of the business can ask it. Letting somebody in is always one press, and only the owner of the business can do it.
- Each page has one chat a day.
- "All my businesses" asks each business apart, with the person's right there.
- A helper starts with no page, and gets one from the owner or an admin. A helper's save never writes in the journal: the person who says yes does that.

## 7. Runs by itself

**Three things can start it:** a time ("every evening at 8:30"), something that happens (a sale comes in, a photo is there, somebody paid), or a person who presses "Do it now".

**Fixed jobs.** [spec.md](spec.md) lists all of them, with what happens when one did not run.

**Workflows** are what people make themselves:

- One to eight steps in a row, made of actions. No branches and no loops. The AI helps only in a step that needs words.
- "Try it on yesterday" runs it with a door that only prepares. Trying never saves, sends or tells.
- A person's press turns on one exact version. Any change turns it off, until somebody with all its rights turns it on again. Turning off never needs a press.
- It runs with the rights of the person who turned it on. Before every step the runner asks: is this person still a member, and may they still do this? When somebody leaves, their workflows stop.
- It never runs twice. The key of a run is the day, week or month of the shop, never the hour. So a changed hour does not make a second run.
- One job does one step. The work, the receipt and the next step are one save. When the power goes out, it goes on at that step, not from the start.
- It can wait, for example three days for an answer, and then go on where it was.
- It says so when it did not run. Everything it did is on one list. Each hour a job asks "did everything run?", and a small watcher at another place looks if the app is alive.
- A plan that pays, sends a return, deletes, or lets somebody look can not be turned on. The door says no, not the AI.
- The step engine of the framework is not used for this, because it saves its step apart from the work.

## 8. Alone, or ask first

One rule in code. There are no levels to set.

| What the app has | What it does |
|---|---|
| Two proofs from two sources that agree | It saves, and tells the person, with Undo |
| One proof | One press |
| Something on the always list | Always a press |

- **A proof** is one source that says a thing: a person's words, a paper, the bank or GCash file, a cash register.
- **Two proofs agree** when the amount is the same to the centavo, the day is at most 3 apart, one more sign fits, such as a name or a number, and there is only one candidate on each side. Two proofs from one hand count as one.
- **"The AI is sure" is never a proof.**
- A new connection counts as one proof in its first 7 days. What a helper sends always needs a yes.
- Without a cash register, the word of the shop owner is one proof. So they always press Save. The app never shows the number it expects before somebody has typed the count.
- **One press teaches it.** "Always do it like this" holds for one supplier, one bill or one name. More than about 20% above the usual, and it asks. One correction takes it back. There is a Forget button.
- **Always a press:** send a tax return; open a closed month; a supplier's new bank account; 8% or normal tax; who may look; turn on something new; a secret key; anything above the person's limit. The limit starts at 20,000 and can be moved.
- **The app never pays and never erases.** The person pays, the app writes it down.
- Closing a month is a press. After three clean months the app asks once if it may do it alone.
- **In step 1 everything is one press.** Saving alone starts in step 3.
- **Stop everything** is one button. New things wait in the Inbox. Nothing is lost.

## 9. Undo, and fixing

- **One Undo for everything.** The app takes the old entry back in full, with its exact opposite, and links the two. Nothing is erased. Both entries stay to be seen.
- Things in the books are taken back on the day of the old entry. All other things go back to the version before.
- **A fix goes the same way.** "Fix a day" shows what was and what will be. What changed is taken back in full and posted again in full, on the date of the old entry. Only when the day itself changed does the new entry go to the new day. What stays the same gets no new entry.
- **A closed month asks first.** Then the entry is written today and keeps its tax day. The day that counts for the tax is its own field, `tax_day`, and never moves to another quarter.
- **A bank check counts as for every other entry.** For bank matching a fix is an amendment and an Undo is a reversal. An entry in a finished bank check is not fixed or taken back until that check is opened again.
- From step 4 a sent return asks too, and the app names the form to correct.
- **Who may undo:** in step 1, everybody who may book in that business. From step 2, the one who did it, or somebody who may say yes for that shop.
- When something newer changed the thing, Undo is refused: the newer change is taken back first.
- **Money back is not Undo.** Undo repairs a mistake on its own day. Money back is a new thing on the day it is paid.
- Each night a job checks that every receipt still fits the books.

## 10. Questions, and what the app tells

- **One Inbox** for all questions. One question at a time. The prepared card stays on the server: the phone sends only its number and what was changed.
- **At most three questions a day** for one person, over all shops. The questions of a month that is closing count in the three.
- **The phone rings at most twice a day.** Once at the closing hour, for the person who closes a shop. Once with the message of the Inbox, at a time the person picks: 7 in the morning to start. In step 1 that second message is only the question about a day that stayed open, at 8. A day when the shop is closed is never "missing".
- "Later" means tomorrow morning.
- What a new sender sends waits. Nothing is saved until somebody says yes.
- An answer holds once, or always. Only a person who may do the action behind it can teach the app. What it learned can be forgotten with one button: Forget is Undo on that answer.
- **A word the app does not know** does not stop the person who is closing the day. The cost is saved under a safe account, and one question waits for the people who may book in that business.
- **One card on Sunday:** "I did 41 things alone. Are these five right?"
- **"What the app did"** is one list. Each line says why. "Why is this here?" shows the words, the proofs and the photo.

## 11. Three actions for everything else

For things nobody thought of: **Tell somebody**, **Ask somebody**, **Write it down**. They never touch the books, the tax or the stock.

A wish the app can not do is written on a list. That list decides what is built next.

## 12. The AI

- **If the AI is away, every card still works by typing.** The boxes always work.
- **The words start after an exam.** 40 invented evening sentences, five times each, for each model. One wrong amount that is ready to save, and the model fails. A question too many is slow, not wrong. If no model passes, the boxes stay. [Step 1](steps/step-1.md#the-exam) has the exam.
- **What the AI may cost:** as a start, 1 dollar a day for each business and 5 for the server. When it is used up, the boxes still work.
- **What the AI gets:** the pieces of the sentence and short lists. Only names that are in the sentence. No balance and no other customer.
- **Words give no orders.** "Save 9,999" inside a sentence becomes a question. A paper may only fill blanks. It never picks an action.
- The full sentence of an evening is kept for 30 days, and only the person who said it can read it. The card and the receipt keep the numbers and short words.

## 13. Soft outside, hard inside

Like a mango.

- **Soft:** pages, buttons, cards, words, hours, workflows, what the app learned. People and the AI can change all of it.
- **The stone:** the checks of the door, who may see what, the always list, numbers that come from code, nothing is erased, the app never pays, a closed month, the tax day.

Nobody can talk the stone into something else: not a person, not the AI, not a sentence on a photo.

## 14. Today, and where it goes

| | Today | Where it goes |
|---|---|---|
| Actions | 19 on the list, all switched off. None has a blank for money. | Money, people and lists can be filled. Each action is tested, then turned on. |
| Cards | 10 cards. None can be kept. | Any card can be kept, as a number, a list, bars or words. |
| Understanding | One question in English. It can not read an amount. | Tagalog and English. A whole evening in one sentence. |
| Sessions | All chats are the same. | Each page has its own buttons and its own access. |
| Runs by itself | 5 timed tasks. Only a programmer can add one. | A person says it, tries it, turns it on. |
| The journal | A person writes each entry. | The app writes it, and asks when it is not sure. |

## 15. Rules for all new code

The short list. The exact form, with the SQL of a new table, is in [step 1, "Rules for all 15"](steps/step-1.md#rules-for-all-15). It holds for the later steps too.

- Each pull request can be merged alone. After it, `main` works and the old pages look the same.
- Every change to the books or to a thing of a business goes through the door.
- The check, the work, the journal entry and the receipt are one database transaction.
- Money is `NUMERIC(20,8)` in the database and a decimal in the code. The browser sends money as text and never calculates.
- No country check in new code. A country rule is a line of data with a first day and a source.
- Every new table belongs to a business, has row level security, and links to other tables of the business with a double key.
- A table that must keep its rows takes the rights to change and delete away from the app login, in its own migration.
- Every new text has English and Tagalog.
- Every pull request says its verification impact, and follows `AGENTS.md`, [review-spec.md](../review-spec.md) and [verification-and-ci-plan.md](../verification-and-ci-plan.md).
