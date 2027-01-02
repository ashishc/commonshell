# Assistant: one window for every project

**Spec:** `docs/cspa-design.md`.

- **S1:** One window shows what needs the person, what changed that they don't know yet, and every project in one line each.
- **S2:** A gate card says what will happen in plain words; the exact command is one click away. One click answers it.
- **S3:** A project's checklist opens in place: yours first, then what is being worked on, what's next, and done folded away with its proof.
- **S4:** Steps can be ticked, skipped (with undo), reopened with a reason, moved up and added.
- **S5:** What the person already knew can be dismissed; more can be asked for.
- **S6:** One chat covers every project. A message names its project only when that isn't clear.
- **S7:** Failures say so, and nothing the person wrote is lost.
- **S8:** It works on a phone.

Fixture: `npx vite` in `apps/desktop` (port 1420), `/tests/harness/assistant.html`, a fake Mac with three projects. `window.fake.calls` is what the window asked the Mac to do.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| CSPA-1 | S1 | Open the window. | Two cards (Shop, Website), three news lines and "1 more", and three projects with "2 of 6", "0 of 2", "1 of 1". |
| CSPA-2 | S2 | Click "Exactly what runs", then Approve. | The full `gh pr merge` command shows. The card goes; the Mac got `answer d1 Approve`. |
| CSPA-3 | S2, S6 | On the Website question click "Something else", write an answer, press Enter. | The question shows above the box. The answer goes to that card and the card goes. |
| CSPA-4 | S3 | Click Shop, then "2 done", then "Full refunds work". | Your step is first, then the one being worked on. The done step shows its proof and "See it" opens the pull request. |
| CSPA-5 | S4 | Open "Customer gets a refund email", click Skip, then Undo. | "Skipped" with Undo; after Undo the step is back. |
| CSPA-6 | S4 | Open "Refunds show in reports", click "Do this next". | It is above "Customer gets a refund email". |
| CSPA-7 | S4 | On a done step click "Not right", give a reason, click "Reopen it". | The step is to do again and shows the reason. |
| CSPA-8 | S4 | Type a step in "Add a step", press Enter. | It is in the list, marked Added, and the field is empty. |
| CSPA-9 | S5 | Click "Knew that", then "Tell me more". | Each line goes. The Mac got `knew 1` and `more 2`, and Website is open. |
| CSPA-10 | S6 | Write a message with no project open, then pick Shop. | It asks which project with a button for each. Picking one sends `pick`. |
| CSPA-11 | S7 | On a phone write "fail", wait 6 s (one refresh). | The reason shows and stays, and "fail" is back in the box. |
| CSPA-12 | S7 | Open with the Mac not answering (`?fail=1`), click "Try again". | The reason shows, then the projects. |
| CSPA-13 | S1 | Open with no projects (`?empty=1`), click "New project", fill it in, Start. | A short line says what to do. The new project is listed. |
| CSPA-14 | S3 | Open Shop, click Pause, then Remove, then Keep. | It becomes "Resume". Remove asks first and Keep changes nothing. |
| CSPA-15 | S8 | Open at 390x844 (`?phone=1`), open Shop and "Refunds show in reports". | Nothing is wider than the screen; buttons are at least 36 px high. |
