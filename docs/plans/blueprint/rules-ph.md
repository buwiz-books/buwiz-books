# Philippine rules

**Checked on December 24, 2026.** These are the rules of the Philippines that the plan leans on: due days, rates and limits. Each one has the place in the plan that uses it, and its sources.

- **In the app, each rule becomes a line of data** with a first day and a source. That file comes with [step 4](steps/step-4.md). Nothing here is fixed in the code. The id, such as PH-05, is the name of the rule in this plan.
- **Check again** before step 4 is built, and each January. The BIR moves due days at the last moment.
- **This is not tax advice.** It is what a research pass found on that day. "Read at the source" says if the official text was opened. The links were not opened again when this file was written.
- The amounts in the examples come from [example.md](example.md). They are invented.

## The days of early 2027

| Day | What is due | Rule |
|---|---|---|
| Monday, January 11 | 12% on foreign online tools paid in December 2026, form 1600-VT | PH-15 |
| Friday, January 15 | The sworn paper that stops tax being kept back. The report on the 13th month pay. | PH-11, PH-14, PH-21 |
| Wednesday, January 20 | Customers give the 2307 for October to December | PH-12 |
| Monday, January 25 | The 3% tax for October to December, form 2551Q | PH-01 |
| Friday, January 29 | The safe day for the stock list of December 31. A 2316 for each worker. | PH-16, PH-27 |
| Monday, February 1 | Rent tax for the last quarter, form 1601-EQ. The yearly paper about the pay of workers, form 1604-C. | PH-14, PH-27 |
| Wednesday, February 10 | Rent tax for January, form 0619-E. 12% on foreign online tools paid in January, form 1600-VT. | PH-14, PH-15 |
| Monday, March 1 | The yearly rent list, form 1604-E | PH-14 |
| Thursday, April 15 | The yearly income tax return for 2026 | PH-06 |
| Monday, April 26 | The 3% tax for January to March, form 2551Q. The safest day to say the 8% again. | PH-01, PH-05 |
| Monday, May 17 | The first income tax form of 2027, form 1701Q. It moves if that day becomes a holiday. | PH-05 |
| Friday, October 15 | The second half of the yearly income tax, if it was above 2,000 | PH-06 |

Which of these days a business has depends on its tax profile. In [the example](example.md): the Carwash pays the 3%, the Carinderia and the Software are on the 8%.

## The rules

### The 3% tax on sales

| Id | Rule | What was found | The plan uses it in | Read at the source |
|---|---|---|---|---|
| PH-01 | The 3% tax: when | Form 2551Q and the money are due 25 days after the quarter ends. For October to December 2026 that is Monday, January 25, 2027. Since 2024 the sale counts, not the money: work that is done but not paid yet counts in the quarter of the work, and the later payment does not count again. The BIR can move the day when its system is down. | Step 4, the tax sheet. Step 1, the field `tax_day`. | yes |
| PH-02 | The 3% tax: the rate | 3% of the sales. It was 1% only from July 1, 2020 to June 30, 2023. The law gives no end day. | Step 4 | yes |
| PH-03 | The 3% tax: who | A small seller of goods or services without VAT, up to 3,000,000 of sales a year. A car wash and an eating place are normal services, with no special tax. This is a reading of the law: no official text names a car wash. Income from keeping or parking cars may fall under another rule with the same 3%, and that rule does not allow the 8%. | Step 4 | yes |

### The 8%

| Id | Rule | What was found | The plan uses it in | Read at the source |
|---|---|---|---|---|
| PH-04 | The 8%: what it is | Who chose the 8% pays no 3% tax and sends no 2551Q for that year. The tax is 8% of the sales above 250,000 in the year. Costs are not taken off. Three limits: other income of the business is added to the sales. An owner who also has a salary does not get the free 250,000. Above 3,000,000 of sales in the year the 8% ends: the normal income tax counts for the whole year, the 3% counts from January until VAT starts, and the 8% already paid is taken off. | Step 4 | yes |
| PH-05 | The 8%: said again each year | It ends each December 31. For 2027 there are three ways to say it. Form 1905 at the start of the year, with the mark on the first income tax form. Or the mark on form 2551Q for January to March, due Monday, April 26, 2027. Or the mark on the first income tax form 1701Q, due Monday, May 17, 2027. April 26 is the safest day. Who misses all of them is on the normal table for all of 2027, with the 3% each quarter, and can not change before 2028. After choosing the 8% there is no way back in that year. | Step 4, the 8% question. The aim for step 4. | yes |

### Income tax

| Id | Rule | What was found | The plan uses it in | Read at the source |
|---|---|---|---|---|
| PH-06 | Yearly income tax | The return for 2026 is due Thursday, April 15, 2027, also for a business on the 8%. Above 2,000 of tax, half may wait until October 15, 2027. The extra month given in 2026 was only for the 2025 return. | Step 4 | yes |
| PH-07 | Costs: 40% or real | On the normal way an owner may count 40% of the sales as costs, without cost papers. The 3% tax is inside the 40%. Sales records are still kept. Or the owner counts real costs with papers, and then the 3% tax is a cost too. The choice is made on the first income tax form of the year and holds for that year. Who did not send that first form is on real costs. | Step 4. Step 3, the mark "no paper". | yes |

### Who may send

| Id | Rule | What was found | The plan uses it in | Read at the source |
|---|---|---|---|---|
| PH-08 | Who may send a return | The terms of the BIR's filing program (August 2022, the newest found) allow a person to send only their own returns, or those of their own organization. Sending for somebody else needs an accredited tax agent and the yes of the client. The taxpayer gives their own e-mail, and the BIR writes to it. Another person may help with the numbers. If a worker of the business may press send is not clear. | The plan, "Whose tax is it". Step 4, "I checked it". | yes |

### Invoices

| Id | Rule | What was found | The plan uses it in | Read at the source |
|---|---|---|---|---|
| PH-09 | Invoices for small sales | A sale of 500 or more needs its own invoice. A smaller one needs it only when the customer asks. At the end of the day one invoice is written for all small sales that had none, when together they reach 500. The 500 follows prices every three years, counted from January 22, 2024. | Step 1, the line after closing a day. | yes |
| PH-10 | What an invoice is | A paper from an app that the BIR has not registered is not an invoice. A bill made in a text or table program is not one either. The invoice is written in the booklet that the BIR allowed a printer to print, or made by a system the BIR registered. Since October 2026: when the customer keeps back tax, the booklet invoice also shows a line "Less: Withholding Tax" with the amount, written by hand or stamped. A business with sales under 3,000,000 does not have to use electronic invoices. | Step 5, "Make a bill". | yes |

### Tax that somebody keeps back

| Id | Rule | What was found | The plan uses it in | Read at the source |
|---|---|---|---|---|
| PH-11 | Tax a customer keeps back: software work | 2% for software work and monthly software plans, for a person and for a company. Every company, school and government office keeps it back, and so does a person who buys for their own business. A private person does not. One exception: an owner with only one paying customer and less than 250,000 in the year can give that customer a sworn paper, by January 15 or before the first payment. Then nothing is kept back. | Step 2, "They paid". Step 5, bills. | yes |
| PH-12 | The 2307: when | The customer gives the 2307 within 20 days after the quarter. For October to December 2026: Wednesday, January 20, 2027. When the owner asks, the customer gives it together with the payment. | Step 4, the 2307 papers. | yes |
| PH-13 | The 2307: what it is worth | The tax that was kept back comes off the income tax only with two things: the sale was reported, and there is a copy of the 2307 with the amount paid and the amount kept. It is the same on the 8%. The line on the invoice does not replace the paper. The owner does not have to prove that the customer paid the BIR. What was kept above the tax of the year moves on, or is asked back. | Step 4 | yes |
| PH-14 | Rent | A business that pays rent keeps back 5% and sends it. There is no smallest amount, and it holds for a small business on the 8% too. Of 15,000, the landlord gets 14,250 and 750 goes to the BIR. Form 0619-E for the first two months of a quarter, by the 10th of the next month: for January 2027, Wednesday, February 10. Form 1601-EQ with its list, by the last day of the month after the quarter: for October to December 2026, Monday, February 1, 2027. A 2307 to the landlord within 20 days after the quarter. Form 1604-E once a year, by March 1. Exception: the landlord is a person with one payer and less than 250,000 a year, and gives a sworn paper by January 15 or before the first payment. Then nothing is kept back, and the tenant sends a list of such people by January 31. With VAT on the rent, the 5% is counted on the rent before VAT. | Step 3, rent. Step 4. | yes |

### Things bought

| Id | Rule | What was found | The plan uses it in | Read at the source |
|---|---|---|---|---|
| PH-15 | Online tools from another country | A business that buys an online service from a foreign company pays 12% on it when the bill has no Philippine VAT, also when the business has no VAT of its own. Form 1600-VT, within 10 days after the month of the payment: paid in December 2026, Monday, January 11, 2027; paid in January 2027, Wednesday, February 10. On 4,500 without VAT that is 540. If the 4,500 has the VAT inside, it is about 482. The bill is read first, so nothing is paid twice. A business without VAT can not get the 12% back: it is part of the cost. In force since June 2, 2025. | Step 3, costs. | yes |
| PH-16 | The yearly stock list | A list of what was in stock on December 31, due 30 days after the year: January 30. In 2027 that is a Saturday, so Friday, January 29 is the safe day. No smallest amount and no exception for small shops was found. It goes to the own BIR office of the business as a file on a stick or disc, with a sworn paper. A shop with very few goods asks its BIR office if a simple list is enough. | Step 5, stock. | yes |

### VAT

| Id | Rule | What was found | The plan uses it in | Read at the source |
|---|---|---|---|---|
| PH-17 | The VAT line | 3,000,000 of sales in a year. Above it the business comes under VAT, and the 8% ends. The number follows prices every three years, counted from January 22, 2024. | Step 4 | yes |

### Workers. The plan uses these only later.

| Id | Rule | What was found | The plan uses it in | Read at the source |
|---|---|---|---|---|
| PH-18 | Time records | A time record for each worker. The worker signs, or puts a thumbmark, for each day, not once for a page. The rule names a punch clock, a record book and a daily time sheet. It does not name apps. A list from an app that is signed twice a month does not meet the words of the rule. | Later: clock in and out. | no, in copies |
| PH-19 | How long records are kept | Labour rules: three years after the last entry, at the shop. Tax rules: five years for books and records. The app says five. | Step 3, papers. Later: clock in and out. | no, in copies |
| PH-20 | Pay sheet and payslip | At each payment a pay sheet that the worker signs: days or hours, rate, pay, what was taken off, what was paid. A payslip for every worker on every payday: the labour office said so in public in 2017, but no official text could be opened. | Later: payroll. | no |
| PH-21 | 13th month pay | At least one twelfth of the basic pay earned in the year, by December 24. Workers paid by the day get it too, after at least one month of work in the year. Overtime, extra pay for rest days and holidays, and allowances do not count. An online report goes to the labour office: for 2026 by January 15, 2027. | Later: payroll. | yes |
| PH-22 | Lowest pay for a day | It depends on the place and on the size of the shop. For a day of up to 8 hours, in service and retail shops: Metro Manila 718 with 15 workers or fewer, and 755 for others, since September 26, 2026. Most of Central Luzon 635, and 645 for others, from December 30, 2026. Aurora 560, and 605 for others. Calabarzon 550 with 10 workers or fewer; for others 645 in the cities, 590 in other big towns and 550 in smaller towns, since October 26, 2026. A shop with a valid small-business certificate (BMBE) is not under these rules. The 600 a day in the pictures is invented. | Later: payroll. | yes |
| PH-23 | Paydays | At least twice a month, and never more than 16 days between two paydays. Paying each day is fine. Pay is real money. | Later: payroll. | yes |
| PH-24 | Hours and extra pay | A full day is up to 8 hours. Each hour after that costs 25% more on a normal day. Work on the weekly rest day costs 30% more. A regular holiday is paid without work and double with work, but this rule is not for service and retail shops with fewer than 10 workers. A special day: no work, no pay, and work costs 30% more. | Later: payroll. | yes |
| PH-25 | Faces and fingerprints | A privacy rule of late 2026 puts faces and fingerprints in the high-risk group. A shop that uses them writes down the risks and the protection first, whatever its size. A name with four numbers is still personal data, but it is not in that group. | Later: clock in and out. | yes |

### Books and yearly pay papers

These two were not among the 25 statements of the check. They come from the planning research of December 23 and 24, 2026, and were not checked a second time.

| Id | Rule | What was found | The plan uses it in |
|---|---|---|---|
| PH-26 | The books for the BIR | Books that are kept with a program count for the BIR only after that program is registered for that business, also for a small business. Until then the business keeps writing the books it has now. | The plan: no official book at the start. Step 4, the books. |
| PH-27 | Yearly pay papers | A business with workers sends form 1604-C once a year. For 2026: Monday, February 1, 2027, because January 31 is a Sunday. Each worker gets a 2316, and Friday, January 29, 2027 is the safe day. The days come from a list of due days by a law firm, and the research marked them "likely". | Later: payroll. Until then only the day is shown. |

## By hand until step 4

The app does no tax work before [step 4](steps/step-4.md). Until then each business does this by hand:

- **Every due day in the table above** that belongs to its tax profile. The taxpayer sends the form in the BIR's own program and pays. The first one is the 3% tax on Monday, January 25, 2027.
- **The books it has now go on,** on paper or in the program that is registered for it (PH-26).
- **The invoice booklet goes on.** A paper from the app is not an invoice (PH-10).
- **Who wants the 8% for 2027 says it again.** The safest day is Monday, April 26, 2027. Without it, the normal tax counts for the whole year (PH-05).
- **The yearly papers:** the pay papers by February 1 and the rent list by March 1 (PH-27, PH-14).
- **Every 2307 and every paper for a cost is kept,** for five years (PH-13, PH-19).

Step 4 aims to be ready before April 26, 2027. If it is not, that day is done by hand too.

## Not settled

- **Two limits may change about January 22, 2027:** the 500 for an invoice (PH-09) and the 3,000,000 for VAT and the 8% (PH-17). No new number was published by December 24, 2026.
- **May 17, 2027 may become a holiday.** Then the first income tax form moves to the next working day (PH-05).
- **A year in which VAT starts in the middle:** how it is filed was not found. The BIR office is asked.
- **The stock list on a Saturday:** advisers do not agree if the day moves to Monday. And a shop with very few goods may need only a simple list (PH-16).
- **Income tax kept back from a foreign cloud company:** a BIR paper of 2026 says it is not automatic, and does not name cloud plans (PH-15).
- **Metro Manila:** a further 25 a day was planned for January 20, 2027. A court has blocked that order, and no final answer was found (PH-22).
- **A payslip on every payday:** no official text was opened (PH-20).
- **The limits of the check:** the BIR pages that list all rules of 2026 did not load, and no official BIR calendar for 2027 was found. Lists of accounting and law firms were used with the BIR files that opened. A rule from the last days of December 2026 can be missing.

## Also found

Not used by the plan yet. The builder of step 4 reads these again.

- **Lower late fees for micro and small businesses** than the old guide of form 2551Q says: 10% on top, 6% interest a year, and half of the fixed fine. [BIR: guide of form 1701-MS](<https://bir-cdn.bir.gov.ph/BIR/pdf/1701-MS%20Guide%20August%202024%20ENCS_Final.pdf>) · [lawphil.net: RA 11976](<https://lawphil.net/statutes/repacts/ra2024/ra_11976_2024.html>)
- **The BIR sorts businesses by size** (December 16, 2026): under 3,000,000 of sales is micro, from there to under 20,000,000 is small. The lower fees end on the day the sales pass the line. [BIR: RMO 33-2026](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMO%20No.%2033-2026_redacted.pdf>)
- **Electronic invoices:** a micro business does not have to use them. For the others the last day moved to April 30, 2027, with the start on May 1, 2027. [BIR: RMC 98-2026, digest](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2098-2026%20Digest.pdf>) · [BIR: RMC 123-2026](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%20123-2026-redacted.pdf>)
- **A short yearly income tax form, 1701-MS,** for micro and small businesses. It is a choice. It works for the normal way and for the 8%, and the BIR's filing program can send it since April 2026. The guide for 2026 returns was not found yet. [BIR: RMC 36-2026](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2036-2026.pdf>) · [BIR: RMC 37-2026](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2037-2026.pdf>)
- **Old tax problems of a micro business** can be closed for 5,000 for each year, until June 30, 2027. [BIR: RR 8-2026](<https://bir-cdn.bir.gov.ph/BIR/pdf/RR%20No.%208-2026_redacted.pdf>)
- **Late in 2026 the BIR moved due days twice at the last moment:** form 2551Q from October 26 to 29, and monthly forms from November 10 to 13. [BIR: RMC 115-2026](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%20115-2026%20redacted.pdf>) · [BIR: RMC 118-2026](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%20118-2026_redacted.pdf>)
- **A yearly online list of workers and their pay** goes to the labour office by January 31. [forvismazars.com](<https://www.forvismazars.com/ph/en/insights/hr-payroll-alerts/dole-labor-advisory-2022-09>)

## Sources

As the research pass of December 24, 2026 gave them.

- **PH-01, The 3% tax: when:** [lawphil.net: ra 11976 2024](<https://lawphil.net/statutes/repacts/ra2024/ra_11976_2024.html>) · [BIR: RR 3-2024 (final)](<https://bir-cdn.bir.gov.ph/BIR/pdf/RR%203-2024%20(final).pdf>) · [BIR: 2551Q Jan 2018 Guide](<https://bir-cdn.bir.gov.ph/local/pdf/2551Q_%20Jan%202018%20Guide.pdf>) · [BIR: RMC No. 115-2026 redacted](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%20115-2026%20redacted.pdf>) · [lawphil.net: proc 1427 2026](<https://lawphil.net/executive/proc/proc2026/proc_1427_2026.html>)
- **PH-02, The 3% tax: the rate:** [lawphil.net: ra 11976 2024](<https://lawphil.net/statutes/repacts/ra2024/ra_11976_2024.html>) · [reyestacandong.com: tax tweets october 2026 tax regulatory updates](<https://www.reyestacandong.com/tax-tweets-october-2026-tax-regulatory-updates/>) · [aureadalaw.com: bir issuances 2026](<https://www.aureadalaw.com/post/bir-issuances-2026>)
- **PH-03, The 3% tax: who:** [lawphil.net: ra 11976 2024](<https://lawphil.net/statutes/repacts/ra2024/ra_11976_2024.html>) · [BIR: 2551Q Jan 2018 Guide](<https://bir-cdn.bir.gov.ph/local/pdf/2551Q_%20Jan%202018%20Guide.pdf>) · [BIR: 35926rr no 9-2007](<https://bir-cdn.bir.gov.ph/BIR/pdf/35926rr%20no%209-2007.pdf>) · [aaccocpas.com: sec 108](<https://www.aaccocpas.com/insights/tax-code/sec-108>) · [alleba.com: sec 125](<https://www.alleba.com/laws/tax-code/sec-125>) · [BIR: RMO NO.23-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RMO%20NO.23-2018.pdf>)
- **PH-04, The 8%: what it is:** [BIR: RR No. 8-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RR%20No.%208-2018.pdf>) · [BIR: RMO NO.23-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RMO%20NO.23-2018.pdf>) · [BIR: RMC No. 34-2025 Annex A](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2034-2025%20Annex%20A.pdf>)
- **PH-05, The 8%: said again each year:** [BIR: RMO NO.23-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RMO%20NO.23-2018.pdf>) · [BIR: RR No. 8-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RR%20No.%208-2018.pdf>) · [BIR: 2551Q Jan 2018 ENCS final rev 3 copy](<https://bir-cdn.bir.gov.ph/local/pdf/2551Q%20Jan%202018%20ENCS%20final%20rev%203_copy.pdf>) · [BIR: RMC 65-2016](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%2065-2016.pdf>) · [lawphil.net: ra 10963 2017](<https://lawphil.net/statutes/repacts/ra2017/ra_10963_2017.html>) · [lawphil.net: proc 1427 2026](<https://lawphil.net/executive/proc/proc2026/proc_1427_2026.html>)
- **PH-06, Yearly income tax:** [BIR: 1701 MS Guide August 2024 ENCS Final](<https://bir-cdn.bir.gov.ph/BIR/pdf/1701-MS%20Guide%20August%202024%20ENCS_Final.pdf>) · [BIR: RMC No. 36-2026](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2036-2026.pdf>) · [lawphil.net: proc 1427 2026](<https://lawphil.net/executive/proc/proc2026/proc_1427_2026.html>)
- **PH-07, Costs: 40% or real:** [lawphil.net: ra 9504 2008](<https://lawphil.net/statutes/repacts/ra2008/ra_9504_2008.html>) · [aaccocpas.com: sec 34](<https://www.aaccocpas.com/insights/tax-code/sec-34>) · [BIR: 1701 MS Guide August 2024 ENCS Final](<https://bir-cdn.bir.gov.ph/BIR/pdf/1701-MS%20Guide%20August%202024%20ENCS_Final.pdf>) · [BIR: RMC No. 34-2025 Annex A](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2034-2025%20Annex%20A.pdf>) · [8box.solutions: rr no 2-2010](<https://8box.solutions/rr-no-2-2010/>)
- **PH-08, Who may send a return:** [mtfcounsel.com: RMC No. 131-2022 with Annex A TOSA](<https://mtfcounsel.com/wp-content/uploads/2022/09/RMC-No.-131-2022-with-Annex-A-TOSA.pdf>) · [BIR: 75037Annex D FINAL ToSA 022513](<https://bir-cdn.bir.gov.ph/BIR/pdf/75037Annex%20D_FINAL%20-%20ToSA%20022513.pdf>) · [assets.kpmg.com: RMC 2026-020 GudielinesforFilingAITRsfor2025](<https://assets.kpmg.com/content/dam/kpmgsites/ph/pdf/InTAX/2026/RMC_2026-020_GudielinesforFilingAITRsfor2025.pdf>) · [BIR: 2551Q Jan 2018 ENCS final rev 3 copy](<https://bir-cdn.bir.gov.ph/local/pdf/2551Q%20Jan%202018%20ENCS%20final%20rev%203_copy.pdf>)
- **PH-09, Invoices for small sales:** [BIR: RMC No. 77-2024](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2077-2024.pdf>) · [lawphil.net: ra 11976 2024](<https://lawphil.net/statutes/repacts/ra2024/ra_11976_2024.html>)
- **PH-10, What an invoice is:** [BIR: RMC No. 98-2026 redacted](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2098-2026%20redacted.pdf>) · [BIR: RMC No. 77-2024](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2077-2024.pdf>) · [lawphil.net: ra 11976 2024](<https://lawphil.net/statutes/repacts/ra2024/ra_11976_2024.html>) · [BIR: RMC No. 112-2026 redacted](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%20112-2026_redacted.pdf>)
- **PH-11, Tax a customer keeps back: software work:** [BIR: RR No. 11-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RR%20No.%2011-2018.pdf>) · [BIR: RMC No 50-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RMC%20No%2050-2018.pdf>) · [offshore-management.com.ph: RR 2-98 Full](<https://www.offshore-management.com.ph/blog/wordpress/wp-content/uploads/2024/05/RR-2-98-Full.pdf>) · [lawphil.net: rmc76 03](<https://lawphil.net/administ/bir/rmc/rmc76_03.pdf>)
- **PH-12, The 2307: when:** [BIR: RR No. 11-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RR%20No.%2011-2018.pdf>) · [BIR: RMC No 50-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RMC%20No%2050-2018.pdf>)
- **PH-13, The 2307: what it is worth:** [offshore-management.com.ph: RR 2-98 Full](<https://www.offshore-management.com.ph/blog/wordpress/wp-content/uploads/2024/05/RR-2-98-Full.pdf>) · [BIR: RMC No. 112-2026 redacted](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%20112-2026_redacted.pdf>) · [BIR: RMC No 50-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RMC%20No%2050-2018.pdf>) · [bdblaw.com.ph: 190 Advisory RMC No20-2026](<https://bdblaw.com.ph/images/advisory/190_Advisory_RMC_No20-2026.pdf>)
- **PH-14, Rent:** [BIR: RR No. 11-2018](<https://bir-cdn.bir.gov.ph/local/pdf/RR%20No.%2011-2018.pdf>) · [lawphil.net: rr17 03](<https://lawphil.net/administ/bir/rr/rr17_03.pdf>) · [ocamposuralvo.com: veto of section 8 of republic act no 11976](<https://www.ocamposuralvo.com/2024/03/14/veto-of-section-8-of-republic-act-no-11976/>) · [deloitte.com: ease of paying taxes act](<https://www.deloitte.com/southeast-asia/en/services/tax/perspectives/ease-of-paying-taxes-act.html>) · [BIR: RMC No. 84-2026 Digest](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2084-2026%20Digest.pdf>) · [forvismazars.com: bir rmc 65-2016](<https://www.forvismazars.com/ph/en/insights/tax-alerts/bir-rmc-65-2016>)
- **PH-15, Online tools from another country:** [BIR: RMC No. 47-2025](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2047-2025.pdf>) · [BIR: RR No. 3-2025](<https://bir-cdn.bir.gov.ph/BIR/pdf/RR%20No.%203-2025.pdf>) · [grantthornton.com.ph](<https://www.grantthornton.com.ph/insights/articles-and-updates1/lets-talk-tax/vat-on-digital-services-what-rmc-59-2026-means-for-taxpayers/>) · [BIR: RMC No. 24-2026 Digest](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2024-2026%20Digest.pdf>)
- **PH-16, The yearly stock list:** [BIR: RMC No 57-2015](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No%2057-2015.pdf>) · [BIR: RMC No. 8-2023](<https://bir-cdn.bir.gov.ph/local/pdf/RMC%20No.%208-2023.pdf>) · [alasoplascpas.com: inventory listing goodbye hard copies hello softcop](<https://alasoplascpas.com/publications/tax-advisory/inventory-listing-goodbye-hard-copies-hello-softcopies/>) · [aureadalaw.com](<https://www.aureadalaw.com/post/2026-bir-annual-compliance-checklist-philippines-inventory-list-loose-leaf-alphalist-and-itr-d>) · [respicio.ph](<https://www.respicio.ph/commentaries/bir-inventory-list-filing-do-zero-inventory-businesses-still-need-to-submit>)
- **PH-17, The VAT line:** [lawphil.net: ra 11976 2024](<https://lawphil.net/statutes/repacts/ra2024/ra_11976_2024.html>) · [BIR: RR 3-2024](<https://bir-cdn.bir.gov.ph/BIR/pdf/RR%203-2024.pdf>) · [BIR: RMO No. 33-2026 redacted](<https://bir-cdn.bir.gov.ph/BIR/pdf/RMO%20No.%2033-2026_redacted.pdf>)
- **PH-18, Time records:** [library.laborlaw.ph: omnibus rules labor code book 3](<https://library.laborlaw.ph/omnibus-rules-labor-code-book-3/>) · [chanrobles.com: implementingrulesofthelaborcode3](<https://www.chanrobles.com/implementingrulesofthelaborcode3.html>) · [library.laborlaw.ph: dole department order no 238 series of 2023](<https://library.laborlaw.ph/dole-department-order-no-238-series-of-2023/>) · [laborcode.ph: dtr meaning philippines daily time record](<https://laborcode.ph/dtr-meaning-philippines-daily-time-record/>)
- **PH-19, How long records are kept:** [library.laborlaw.ph: omnibus rules labor code book 3](<https://library.laborlaw.ph/omnibus-rules-labor-code-book-3/>) · [globalcompliancenews.com](<https://www.globalcompliancenews.com/2023/05/18/https-insightplus-bakermckenzie-com-bm-employment-compensation-philippines-dole-issues-revised-labor-inspection-rules_05162023/>) · [lawphil.net: ra 11976 2024](<https://lawphil.net/statutes/repacts/ra2024/ra_11976_2024.html>)
- **PH-20, Pay sheet and payslip:** [library.laborlaw.ph: omnibus rules labor code book 3](<https://library.laborlaw.ph/omnibus-rules-labor-code-book-3/>) · [sunstar.com.ph: labor department to employers issue pay slips](<https://www.sunstar.com.ph/more-articles/labor-department-to-employers-issue-pay-slips>) · [laborcode.ph: payslip requirements philippines](<https://laborcode.ph/payslip-requirements-philippines/>)
- **PH-21, 13th month pay:** [nwpc.dole.gov.ph: Workers Statutory Monetary Benefits Handbook 2024 Ed](<https://nwpc.dole.gov.ph/wp-content/uploads/2024/11/Workers-Statutory-Monetary-Benefits-Handbook-2024-Edition.pdf>) · [pmap.org.ph](<https://pmap.org.ph/circular-no-2026-075-labor-advisory-no-21-series-of-2026-guidelines-on-the-payment-of-thirteenth-month-pay/>) · [lawphil.net: pd 851 1975](<https://lawphil.net/statutes/presdecs/pd1975/pd_851_1975.html>)
- **PH-22, Lowest pay for a day:** [nwpc.dole.gov.ph: Wage Order No. NCR 28](<https://nwpc.dole.gov.ph/wp-content/uploads/2026/09/Wage-Order-No.-NCR-28.pdf>) · [nwpc.dole.gov.ph: Wage Order No. RTWPB III CENTRAL LUZON 27](<https://nwpc.dole.gov.ph/wp-content/uploads/2026/12/Wage-Order-No.-RTWPB-III-CENTRAL-LUZON-27.pdf>) · [nwpc.dole.gov.ph: Wage Order No. IVA CALABARZON 23](<https://nwpc.dole.gov.ph/wp-content/uploads/2026/10/Wage-Order-No.-IVA-CALABARZON-23.pdf>) · [nwpc.dole.gov.ph: ncr](<https://nwpc.dole.gov.ph/ncr/>) · [legal500.com](<https://www.legal500.com/intelligence/philippines/employment-and-hr/dole-issues-wage-order-no-ncr-28-amid-pending-litigation-over-wage-order-no-ncr-27>) · [nwpc.dole.gov.ph: Workers Statutory Monetary Benefits Handbook 2024 Ed](<https://nwpc.dole.gov.ph/wp-content/uploads/2024/11/Workers-Statutory-Monetary-Benefits-Handbook-2024-Edition.pdf>)
- **PH-23, Paydays:** [lawphil.net: pd 442 1974](<https://lawphil.net/statutes/presdecs/pd1974/pd_442_1974.html>) · [library.laborlaw.ph: omnibus rules labor code book 3](<https://library.laborlaw.ph/omnibus-rules-labor-code-book-3/>)
- **PH-24, Hours and extra pay:** [nwpc.dole.gov.ph: Workers Statutory Monetary Benefits Handbook 2024 Ed](<https://nwpc.dole.gov.ph/wp-content/uploads/2024/11/Workers-Statutory-Monetary-Benefits-Handbook-2024-Edition.pdf>) · [lawphil.net: pd 442 1974](<https://lawphil.net/statutes/presdecs/pd1974/pd_442_1974.html>) · [gmanetwork.com: story](<https://www.gmanetwork.com/news/money/economy/1004230/dole-releases-2027-holiday-pay-rules/story/>) · [lawphil.net: proc 1427 2026](<https://lawphil.net/executive/proc/proc2026/proc_1427_2026.html>)
- **PH-25, Faces and fingerprints:** [reyestacandong.com: npc updates pia guidelines key changes for organiz](<https://www.reyestacandong.com/npc-updates-pia-guidelines-key-changes-for-organizations/>) · [privalex.com.ph](<https://www.privalex.com.ph/post/npc-circular-no--2026-01-what-the-new-privacy-impact-assessment-rules-require-and-how-they-differ-fr>) · [lawphil.net: ra 10173 2012](<https://lawphil.net/statutes/repacts/ra2012/ra_10173_2012.html>)
- **PH-26, The books for the BIR:** [BIR: RMO 9-2021](<https://bir-cdn.bir.gov.ph/local/pdf/RMO%20No.%209-2021.pdf>) · [BIR: RMC 3-2023](<https://bir-cdn.bir.gov.ph/local/pdf/RMC%20No.%203-2023.pdf>)
- **PH-27, Yearly pay papers:** [BIR: guide of form 1604-C](<https://bir-cdn.bir.gov.ph/local/pdf/1604-C%20Guidelines%20Jan%202018%20Final.pdf>)
