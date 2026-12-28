# CXMail iOS

CXMail's existing blue accent (#2f6fde); system neutral grays, semantic grouped canvas and label colors.
System typography and native controls. Radius scale: Capsule, 8 (chips), 12
(message surfaces), 16 (chat surfaces); continuous corners only. No custom shadows.
Native Mail is the navigation reference: mailbox -> message push, a modal composer,
native swipe/context actions, large collapsing titles, bottom reader actions.
Honor all safe-area edges: the Duo's 84-point status column is not usable space.
Liquid Glass is explicitly requested: use native glass on compact navigation,
account/filter chrome and floating action capsules, with neutral depth behind it.
Mail rows stay dense and unboxed; email documents keep their own formatting.
Open wide and flat: narrower inbox, wider reader. Partially folded: two panes,
the active 40-point division kept free. Open tall: full-width reader with an
inbox drawer over it, initially closed. Closed: mailbox-to-message navigation.
Selection, draft and chat state live above adaptive branches.
The reader has no navigation heading in any layout: an empty title also makes the
closed Duo drop its title band. Sender row first (36pt initial, name, domain seal,
date, recipients; one 44pt target that opens the details), then the subject right
above the email. A failed domain check is a red shield plus words, never colour alone.
The iOS icon uses the actual desktop CXMail artwork, not a generic envelope.
Mail chat and compose are native toolbar items in the Duo's right rail, closed and
open wide (the drawer's top bar when open tall), never floating over mail. Chat follows
T3's composer/transcript structure: multiline text above an internal send/stop
control, a centered reading column, neutral user bubbles and unboxed Markdown
assistant responses. Keep tool activity collapsed and permission controls explicit.
Docked chat uses native columns with a draggable divider, at least 300pt per pane.
Preserve the active division; narrow windows return to floating chat. Conversation,
unsent input and split preference survive docking and popping out.
Draft review ends with a compact trailing glass send capsule: a 48pt paper plane
and 44pt options control. No opaque footer or full-width blue CTA. The menu offers
Send now and Schedule send; scheduling uses native date and confirmation controls.
Campaign screens: one status card first, then what needs a person, then the emails. A
decision sits in a bar at the bottom over the content (`CampaignBar`), as a full-width
capsule, with one plain line on what happens next. Questions are sheets as tall as their
text (`CampaignQuestion`). `mailGood` and `mailCaution` are the only status colours, and a
symbol and words always say the same thing. No codes, digests or field names on screen.
Holding a campaign email shows it as a page, like Mail: who it's to, the subject, the
words, the footer, as tall as they need. Too long fades at the bottom and never loses its
middle. What the words don't say (new wording, on hold, follow-ups) stays under a hairline.
