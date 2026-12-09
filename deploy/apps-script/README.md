# Email invites through Google Apps Script

CasaTune can send its emails through a small script in a Google account instead of a mail server. You don't need a mail password on the server, and scheduled sessions become real Google Calendar invites that guests can answer with Yes/No/Maybe.

What it sends:

- **Scheduling a session with invitees** creates an event on this account's Google Calendar. The invitees and the host are guests, and Google sends the invites. The event holds the join link.
- **Deleting a scheduled session** cancels that event, and the guests are told.
- **"Invite by email" in a call** sends a plain email with the link. Replies go to the host.

Every invite shows this Google account as the organiser, so use an account people will recognise, ideally a shared studio account rather than someone's personal one.

Daily limits: about 100 email recipients a day from a personal Gmail account, about 1,500 from Google Workspace.

## Setup (about 10 minutes)

1. **Make a secret key.** It's a random string the server and the script share, so nobody else can send email through the script. In PowerShell:

   ```powershell
   $b = New-Object byte[] 24; [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b); ($b | % { $_.ToString('x2') }) -join ''
   ```

   Keep it handy for steps 4 and 8, and don't share it anywhere else.

2. **Create the script.** Signed in as the account that should send the invites, go to <https://script.google.com>, click **New project**, and name it "CasaTune mail".

3. **Paste the code.** Replace everything in `Code.gs` with the contents of [`Code.gs`](Code.gs) from this folder, then save (Ctrl+S).

4. **Store the secret key.** Open **Project Settings** (the gear icon). Under **Script properties**, click **Add script property**, enter `CASATUNE_SECRET` as the property and your key from step 1 as the value, then **Save**.

5. **Add the Google Calendar service.** In the editor, click **+** next to **Services**, pick **Google Calendar API**, and click **Add**. With it, invites never carry a Google Meet link (sessions happen in CasaTune) and deleting a session sends Google's own cancellation notices. Without it, invites get a Meet link whenever this account's Google Calendar setting "Automatically add Google Meet video conferences to events I create" is on, and the script emails cancellations itself.

6. **Grant permissions.** Pick the `setup` function in the toolbar and click **Run**. Google asks you to allow sending email and managing your calendar; allow both. If you see "Google hasn't verified this app", that's your own script: click **Advanced**, then **Go to CasaTune mail**. The log should show `Secret set: true`.

7. **Publish it as a web app.** Click **Deploy**, then **New deployment**. Click the gear next to "Select type" and choose **Web app**. Set:
   - **Execute as:** Me
   - **Who has access:** Anyone

   The secret key is what keeps it private. Click **Deploy** and copy the **Web app URL** (it ends in `/exec`).

   On Google Workspace, if "Anyone" isn't offered, a Workspace admin has to allow it (Admin console: Apps, Google Workspace, Drive and Docs, sharing settings).

8. **Tell the server.** Add both values to `/opt/casatune/deploy/.env`:

   ```
   APPS_SCRIPT_URL=https://script.google.com/macros/s/…/exec
   APPS_SCRIPT_SECRET=<your key from step 1>
   ```

   Then restart the app:

   ```sh
   cd /opt/casatune/deploy && docker compose up -d casatune
   ```

9. **Check it.** Run `docker compose logs casatune | grep -i email`. You should see "email via Apps Script is working" and how many emails are left today. In the app, the Schedule form now has an invitee field, and calls show "Invite by email".

## If it's slow sometimes

From a server, Google never answers about half of the requests, and answers the rest in a few seconds. The server gives each try 10 seconds and tries up to 12 times, each try with the same request id, and the script runs a repeated request only once, so nobody gets an invite twice. Scheduled invites and "Invite by email" are sent in the background, so nobody waits on Google. To see failures, run `docker compose logs casatune | grep -i "Apps Script"`.

## Changing the code later

After editing `Code.gs`, click **Deploy**, then **Manage deployments**. Edit the existing deployment (pencil icon), choose **Version: New version**, and click **Deploy**. This keeps the same URL; a *new* deployment would get a different URL.
