# Step 2: Your own sessions

**Status:** outline, not started. It gets an exact list of pull requests, like [step 1](step-1.md), when step 1 and the seven evenings are done. That list is written against the code as it is then.

Ask, keep the card, choose the buttons. A helper sends, the owner of the business says yes.

Pictures: [Cards](https://claude.ai/artifact/LYXqUPTwVqA4L54AX1DU9b), [Sessions](https://claude.ai/artifact/EHq9VsmGjCDLinAMdnjNuR), [Runs by itself](https://claude.ai/artifact/G6U9qQaom56ZNKex5oggWB). Older pictures of parts of it: [Inbox](https://claude.ai/artifact/SrGPVpRf4id4RtmGz48CWP), [Menu](https://claude.ai/artifact/VKyFipxhjq1gVzzZo8Sdo7), [Who owes me](https://claude.ai/artifact/8nJKkUG5BURKpT3FqdKe12), [My businesses](https://claude.ai/artifact/W3dNcncgPfBMTGMGyHZJKQ). They are private pages, see [pictures.md](../pictures.md).

## What a person gets

- **A page that is theirs.** They ask something, like the card, and press "Keep this". The card stays, with new numbers each day. Nobody designs a dashboard. They can make more pages, each for one job.
- **Buttons of their own.** "Make it a button" keeps an action with its blanks filled: "Helper ₱500, paid" is one press.
- **Things that come by themselves.** "Do this every …" under a card. Try it on yesterday, then turn it on.
- **One Inbox** for every question, one at a time.
- **A helper** can send a day or a cost. Nothing is saved until a person who may say yes presses.
- **Who owes me:** one page of people, and "they paid".
- **Single sales, money back, and moving money** between the drawer, the box, GCash and the bank.
- **Tell somebody, Ask somebody, Write it down** for everything nobody thought of.
- **Stop everything:** one button.
- **One message from the Inbox each day,** at a time the person picks, 7 in the morning to start: at most three questions, for all shops together. It takes over the 8 am question of step 1.

## The rules

How sessions, cards and workflows work is in [engine.md](../engine.md), sections 5 to 7 and 10. This file holds the rules of the features that come with this step.

**The Inbox** (picked by the owner, [BP-08](../decisions.md))

- One question at a time. The questions open first.
- A message comes once a day, at a time the person picks.
- An answer can be ticked "always do this".
- What a new sender sends waits. Nothing is saved until somebody says yes.
- "Later" means tomorrow morning.
- At most three questions a day for one person, over all shops.

**The three doors** (picked by the owner, [BP-09](../decisions.md))

- A person sees three doors: Inbox, Records, Taxes. The box to speak or type comes first.
- Records comes with this step. The old side menu goes behind one line in it: "For the bookkeeper".
- Taxes comes with step 4.
- Two shops of one business are shown together.

**The helper**

- A helper sees only what the helper sent. Live updates follow the same rule: a person gets only what that person may see.
- A helper starts with no page. The owner or an admin makes one for them, and only its buttons work.
- What a helper saves never writes in the journal. The person who says yes does that. Until then the day is "waiting".
- The total that an owner types counts at once. The total of a helper waits for a yes.
- Who may say yes, and for which shops, is set for each member.
- Letting somebody in is always one press, and only the owner of the business can do it.

**Who owes me**

- One page of people, for a lunch of 95 and for a bill of 20,000.
- "Dodong paid 100" is never a new sale.
- When less came than the bill says, the app always asks. 29,400 came for a bill of 30,000: "They kept 600 for the BIR?" Then the app waits for the 2307 paper, which comes with step 4.
- It saves alone only when the bank and one bill agree, to the centavo and with the name.
- Bills for customers come in step 5.

**Single sales and money**

- One total a day is enough. A single sale written before the total is inside it. One written after it asks once: "Is this already in the 4,200?"
- Money back: the money goes back today, the old sale stays on its day. It is always one press.
- "I took 300" is money moved from the drawer to the owner. It is not a cost.

**Stop everything**

- One press, also by voice. New things wait in the Inbox. Nothing is lost.

## How it is built, in this order

**Cards**

1. What is saved for a card: action, version, blanks, parts, title, wide or not. Blanks stay words, such as "this month".
2. Never the raw text of the drawing library. It changed in a breaking way four times in one month.
3. Free when it only looks: the AI picks parts and their order, up to five parts in a card. A number in it always points to an action, and our code puts it in.
4. Strict when it saves: one plan, one card, one press.
5. A page runs as the person who looks. Each card stops after 3 seconds and says so.
6. The ten cards of today become these parts. The 14 operations of today that only look become actions behind the door.

**Sessions**

7. `page.make` makes a page with a name, a job and its buttons. For oneself it is free. For somebody else it is a question to them, and only the owner or an admin can ask it.
8. Two checks in the door: the right of the person, always. The list of the page, when `only_these` is on. For a helper and for another program it is always on.
9. For everybody else the AI looks in the list of the page first, then in all the person may do.
10. "All my businesses" asks each business apart, with the person's right there. One tax number is one set of books, and a set of books can have many shops.
11. A helper starts with no page and gets one from the owner or an admin. A helper's save never writes in the journal: the person who says yes does that.
12. A page remembers only taste: order, words, hour. Facts live once, in `learned_answers`.
13. The old side menu goes behind one line in Records: "For the bookkeeper".

**Runs by itself**

14. Step 1 has only fixed jobs that ask: at closing time, and at 8 the next morning. Workflows that people make themselves come with this step.
15. One job does one step. The work, the receipt and the next step are one database save.
16. The key of a run is the day, week or month of the shop, never the hour.
17. A press turns on one exact version. Any change turns it off, until somebody with all its rights turns it on again.
18. Before every step: is this person still a member, and may they still do this?
19. The framework has a step engine too. It is not used now, because it saves its step apart from the work.
20. One to eight steps in a row. No branches and no loops.

## It is ready when

- [ ] A kept card shows the same number as the report
- [ ] "Today" is today, also tomorrow
- [ ] Jen never gets the number of another shop, not even hidden
- [ ] "Why was this week weaker?" may look up to four times, and saves nothing
- [ ] Two people have two pages on the same books
- [ ] No page shows more than the person may see
- [ ] A helper sees only what the helper sent. Every address of the app is tried as a helper
- [ ] Every change of a page can be taken back
- [ ] The plug is pulled in each step of a workflow, and nothing is done twice
- [ ] A workflow waits three days, then goes on where it was
- [ ] The hour is changed from 8 to 9, and it does not run twice that day
- [ ] Somebody leaves the shop, and their workflows stop

## What it adds

4 new tables, 17 actions and 4 jobs. It adds fields to 4 tables of step 1 and changes 5 old tables. All of them are in [the one list](../spec.md#step-2-your-own-sessions).

The role "helper" is new. [v1-decisions.md](../../v1-decisions.md) has five roles today, so the exact list of this step changes that file too.

## What step 1 leaves for this step

- `sale.add` and `money.move`. Until then a sale after the total is a fix of the day, and the old transfer page moves money.
- The tax that a customer kept back. In the example, 600 of an old bill stays open until "They paid" has its blank for it.
- The state "waiting" of a shop day. Step 1 makes it, this step uses it.
- From this step, the watcher writes to the founder of the server when the nightly copy is missing.

## Open points

- Only the Inbox was drawn at the level of a screen, on the older page. The other cards of this step are made from the eight parts and are not drawn one by one.
- Which open items of the older plans this step finishes or replaces is not matched yet. See [open-questions.md](../open-questions.md).

## What we learned

Written when this step is done.
