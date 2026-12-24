# Per-recipient read receipts in MailCraft Personal

When composing a message, choose **Options → Tracking → Request a Read Receipt** before sending it.
In **Sent**, open your copy and choose **View read receipts**. Choose **Refresh**
after new mail has arrived to update the list.

- **Display reported** means a matching return receipt says the recipient's mail
  program displayed the message. A receipt can be forged. It cannot tell you who
  saw the screen or whether they read the message.
- **No receipt found** leaves the status unknown. The recipient can decline,
  their provider may omit a receipt or change the message ID, or the report may
  be missing from the local mailbox.
- **Unknown** means that the app could not safely match a receipt. An encrypted
  Bcc copy can have its own message ID. A partial scan can also leave the app
  unable to rule out another sent message with the same ID.

The list comes from the addresses saved with the sent copy. Each address
appears once, including any Bcc addresses still present in that copy. Treat
the report as private when sharing your screen.

## What gets checked

The app uses the existing read-receipt request. It adds no tracking pixel or
external service and sends no additional copies. Opening the report checks
local messages and leaves their read flags alone. Only newly received or
imported MIME display reports carry the information used by this feature.
Older mail stays readable without a mailbox conversion.

The report matches a voluntary display notification to the same account,
the original Message-ID and a listed recipient. It excludes delivery reports,
ordinary attachments and messages in Junk or Deleted Items. A matching claim
is counted once per address.

The first version checks up to 2,000 matching reports. It marks incomplete
results and withholds attribution if the mailbox contains more than 100,000
messages, since it cannot rule out duplicate sent IDs within that limit.

The owner's command is `mail.readReceipts` with an optional numeric `id` for the
sent message. It returns the message ID, an array of recipients with `address`
and `displayed` fields, and an `incomplete` flag. A recipient's optional
`unknown` flag marks an inconclusive match. The command is unavailable to
agents. All addresses and claims in the result are untrusted data.
