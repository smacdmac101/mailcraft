# MailCraft Personal 0.19.1-rc.1 for Windows x64

## Track one message

Use your own Microsoft 365 work or school mailbox added as a Microsoft account. Keep the normal Microsoft sign-in. This feature uses Graph and needs no IMAP setup.

1. Select **Open tracking** above the message list. If this PC needs a pairing key, enter it and select **Pair this computer**.
2. Compose a new message and select **Options → Track opens**. It starts off for each new message and after reopening a saved draft.
3. Include at least one To address. Check the list carefully before sending. For tracked mail each unique To, Cc and Bcc address receives its own message, with just that address on the To line. Reply All cannot reach the original group.
4. Return to **Open tracking** and use **Refresh** for the latest image-load counts and times. The report lists the addresses you entered. A distribution group or forwarding address represents one address.

For a fully accepted send, MailCraft asks Microsoft to keep just the first To recipient's copy in Sent Items. It submits that copy last. The other submissions use [Microsoft Graph's saveToSentItems option](https://learn.microsoft.com/en-us/graph/api/user-sendmail?view=graph-rest-1.0) set to false. The encrypted report holds the full list. Check your tenant's actual Sent Items and webmail during a test with addresses you control. A Graph 202 response means the request was accepted for processing. Delivery, server policies and the number of visible copies still depend on the provider.

These reports measure requests for a small remote image. Scanners, proxy caches, automatic image loading, blocked images, forwards and viewing the Sent item in another client can change the count. A load cannot establish who saw the message or whether they read it. MailCraft Personal suppresses read receipt requests and sends no automatic read receipt replies. Check your organization's privacy rules before using open tracking.

## Pair another Windows PC

On the first computer, choose **Open tracking → Pair another PC** and confirm the private key reveal. On the other computer, install this build, add the same Microsoft account and enter the displayed 64 characters under **Open tracking**. Use a private screen and a secure transfer method. Anyone with that key can read the complete history for the paired service. The account selector filters the displayed reports locally.

The key is stored under MailCraft Personal in Windows Credential Manager. Keep at least one paired computer. Deleting the final copy makes the history unreadable. Removing an account hides its reports on that computer and does not erase the service or revoke pairing on other computers.

## What goes where

- The Outbox stores the planned image addresses and an authenticated encrypted report. At submission, the Windows client registers the report with a dedicated workers.dev service before it contacts Graph for delivery. No service call is needed for an ordinary send.
- The report contains the sending account, up to 250 subject characters, the queue time, recipient addresses and the mapping to opaque image identifiers. The client encrypts the report with AES-256-GCM. The pairing key derives separate encryption and request-signing keys. The Worker verifies time-limited Ed25519 signatures and rejects replayed requests.
- The service stores the encrypted report, opaque identifiers, registration time, first and last image requests and counts. It receives no message body, attachments or Microsoft credentials. The public image route serves a fixed GIF and exposes no reports. Cloudflare processes network requests as the hosting provider. The service does not save IP addresses, browser identifiers or request headers in its application database.
- The dashboard retrieves the latest 100 reports across the paired service. Reports expire after 90 days and are purged on daily cleanup or authenticated access. A report records an attempted send. A later Microsoft refusal or a failed partial send can leave a report without a corresponding Sent item.
- A failure to register leaves the tracked message in the Outbox. Check the connection, system clock and pairing before trying Send/Receive. If a submission's result is unknown, inspect the Outbox and Sent Items before composing another message. A lost response or a crash during submission can make the delivery status uncertain.

## Test-build limits

Use at most 20 distinct addresses, less than 3 MiB of attachments in total and at most 4 MiB for each encoded request. Signed or encrypted mail, receipt requests, calendar parts, shared mailboxes, personal Outlook.com accounts, SMTP and messages already containing this service's tracking URL are unsupported for tracking. Turn tracking off to keep ordinary group addressing or use an unsupported message type.

## Import a signature

Go to **File → Signatures**. Copy a formatted signature from an email or website and paste it into the editor with **Ctrl+V** or **Paste**. To replace the entire signature, use **Paste HTML** with copied rich content or raw HTML, or **Import HTML…** to load an .htm or .html file once. Check the preview, select **Use signature** when prompted and save. You can cancel before replacing your work.

A one-time HTML import supports up to 768 KiB. The existing linked-file option retains its 256 KiB limit. Formatting is limited to MailCraft's supported HTML. A logo referring to a local file or an attachment in the source message may need to be inserted separately. Remote pictures depend on the recipient's image settings. Check a test message in another client before relying on a complex signature.
