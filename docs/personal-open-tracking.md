# MailCraft Personal 0.20.0-rc.2 for Windows x64

## Set up your first PC

1. Add your own Microsoft 365 work or school account as a Microsoft account. In **File → Options → Mail**, select **Enable open tracking** and **Set up tracking or view history**.
2. Select **Use this PC as master**. MailCraft creates a random private pairing key in Windows Credential Manager. Reopening setup on this PC retrieves the pending key.
3. Choose **Copy public verification key**. In the Cloudflare dashboard under **Workers & Pages**, open **mailcraft-open-test → Settings → Variables and Secrets**. Set the **VERIFY_KEY** text value to the public key and deploy. Only the service owner should do this, once. Replacing an active key disconnects existing PCs and may make previous reports unreadable. Never put the private pairing key in Cloudflare.
4. Select **Verify and activate**. MailCraft checks access to the service before enabling tracked sends. If verification fails, check the deployed public value, PC clock and network, then try again with the saved key.

## Tracking and Reply All

- In **File → Options → Mail** turn on **Track all new messages, replies and forwards by default** to include Reply All. Change **Options → Track opens** on any individual message. Reopened drafts start untracked.
- Each send is one Graph request. Your original To and Cc lists remain visible for Reply All. Only addresses you put in Bcc are hidden by the provider. The normal Sent Items filing behavior applies. A successful submission means Microsoft accepted the message for processing.
- An empty circle indicates no image loads. A filled circle shows activity. Hover for the full count and click for recipients and first and latest load times. Group mail uses one shared image, so individual opens are unknown.
- Sent indicators require the sent copy's tracking header. A preview may need the full message downloaded. Inbox indicators refer to your tracked reply or forward, matched by the original message ID and sender. Only linked messages show indicators.
- History refreshes with mail checks or when you use **Open tracking → Refresh**. Disabling tracking stops further automatic checks and pauses tracked Outbox messages. It cannot recall messages or stop loads of images already sent.

These reports measure requests for a small remote image. Scanners, proxy caches, automatic image loading, blocked images, forwards and viewing the Sent item in another client can change the count. A load cannot establish who saw the message or whether they read it. MailCraft Personal suppresses read receipt requests and sends no automatic read receipt replies. Check your organization's privacy rules before using open tracking.

## Pair another Windows PC

On the first computer, choose **Open tracking → Pair another PC** and confirm the private key reveal. On the other computer, install this build, add the same Microsoft account and choose **Pair with another PC** under **Open tracking**. Enter the 64 private characters and choose **Pair this computer**. Use a private screen and a secure transfer method. Anyone with that key can read the complete history for the paired service. The account selector filters the displayed reports locally.

The key is stored under MailCraft Personal in Windows Credential Manager. Keep at least one paired computer. Deleting the final copy makes the history unreadable. Removing an account hides its reports on that computer and does not erase the service or revoke pairing on other computers.

## What goes where

- The Outbox stores the planned image addresses and an authenticated encrypted report. At submission, the Windows client registers the report with a dedicated workers.dev service before it contacts Graph for delivery. No service call is needed for an ordinary send.
- The report contains the sending account, up to 250 subject characters, the queue time, recipient addresses a shared opaque image identifier and, for a linked reply or forward, the original message ID and sender. The client encrypts the report with AES-256-GCM. The pairing key derives separate encryption and request-signing keys. The Worker verifies time-limited Ed25519 signatures and rejects replayed requests.
- The service stores the encrypted report, opaque identifiers, registration time, first and last image requests and counts. It receives no message body, attachments or Microsoft credentials. The public image route serves a fixed GIF and exposes no reports. Cloudflare processes network requests as the hosting provider. The service does not save IP addresses, browser identifiers or request headers in its application database.
- The dashboard retrieves the latest 100 reports across the paired service. Reports expire after 90 days and are purged on daily cleanup or authenticated access. A report records an attempted send. A later Microsoft refusal or an interrupted submission can leave a report without a corresponding Sent item.
- A failure to register leaves the tracked message in the Outbox. Check the connection, system clock and pairing before trying Send/Receive. If a submission's result is unknown, inspect the Outbox and Sent Items before composing another message. A lost response or a crash during submission can make the delivery status uncertain.

## Test-build limits

Use at most 20 distinct addresses, less than 3 MiB of attachments in total and at most 4 MiB for each encoded request. Signed or encrypted mail, receipt requests, calendar parts, shared mailboxes, personal Outlook.com accounts, SMTP and messages already containing this service's tracking URL are unsupported for tracking. To send an unsupported message type, turn off tracking for that message. Old partially submitted or split-delivery plans cannot be resumed. Review the Outbox and Sent Items before recreating a message.

## Import a signature

Go to **File → Signatures**. Copy a formatted signature from an email or website and paste it into the editor with **Ctrl+V** or **Paste**. To replace the entire signature, use **Paste HTML** with copied rich content or raw HTML, or **Import HTML…** to load an .htm or .html file once. Check the preview, select **Use signature** when prompted and save. You can cancel before replacing your work.

A one-time HTML import supports up to 768 KiB. The existing linked-file option retains its 256 KiB limit. Formatting is limited to MailCraft's supported HTML. A logo referring to a local file or an attachment in the source message may need to be inserted separately. Remote pictures depend on the recipient's image settings. Check a test message in another client before relying on a complex signature.
