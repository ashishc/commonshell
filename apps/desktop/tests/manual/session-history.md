# Session history: Kiro conversations: manual test cases

Run against the test bridge (`scripts/test-history-ui.sh` state). In that state, HOME is a
temp folder with one saved Kiro conversation (`~/.kiro/sessions/<folder>/sess_hist/`), and
`sessions.json` has a closed Kiro tab pointing at it, plus a closed Kiro tab that never got
a Kiro session id.

1. Open the app and click Sessions in the title bar. The history list opens.
2. The closed Kiro tab "Kiro dropdown fix" is listed under Recent, with a KIRO badge before
   its title: in the Sessions list, and in the start page's recent sessions behind it.
3. Its preview is Kiro's first prompt: "Fix the dropdown, it is cut in half".
4. Its time is when Kiro last changed the conversation ("10 Nov"), not when the tab was
   closed ("just now").
5. The closed Kiro tab that never got a Kiro session id ("Kiro never started") isn't listed:
   there is nothing to resume.
