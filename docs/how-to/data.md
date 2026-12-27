# Fill titles from a spreadsheet or web address

Keep names, scores or headlines in a table. Titles read the table, so you change the
spreadsheet and the screen follows.

## Add a table

1. Click **Data → Set up…**.
2. Type a name, such as `Scores`.
3. Click **Choose file…**, or paste a web address.
4. Click **Add table**. The rows appear below.

| It can read | Notes |
|---|---|
| CSV | From any spreadsheet program |
| Excel (`.xlsx`, `.xls`) and `.ods` | Type the name of the sheet, or leave it empty for the first. Save the file to update the title. Percent signs and currency symbols are not kept |
| Google Sheets | Paste the link from **Share**. Anyone with the link must be able to view the sheet. If a sheet name is misspelled, Google gives the first sheet |
| JSON | Each object of a list is a row. If there are several lists, type the path, such as `league.teams` |
| XML | Each repeated element is a row. A path works here too |
| RSS and Atom | Each news item is a row |
| Text (`.txt`) | Each line is a row, in the column `Text` |
| Live chats | See [Show comments of a live chat](#show-comments-of-a-live-chat) |

Mixora looks for changes every 5 seconds; you can change that. If the file or address stops
working, the last rows stay on screen and the window says what is wrong.

## Show it in a title

In the title's **Edit** window, click **+ Data**, the table and a column. To show a picture
whose file name is in the table, choose the column under **As image**.

You can also type these in any text:

| Type | Shows |
|---|---|
| `{Scores.Team}` | Team in the current row |
| `{Scores.Team:3}` | Team in row 3, whichever row is current |
| `{Scores.Team:all}` | Every team, each on its own line. In a ticker, each is one message |

For a table of standings, use `{Scores.Team:1}`, `{Scores.Team:2}` and so on.

## Show comments of a live chat

1. In **Data → Set up…**, type a name, such as `Comments`, and put the chat in **From**:

   | Chat | Type |
   |---|---|
   | Twitch | The channel, such as `twitch.tv/name` |
   | YouTube | The link of the live stream. Put a YouTube Data API key in **API key** |
   | Any IRC server | `ircs://server/channel`, or `irc://` without encryption |

2. Click **Add table**. Comments appear below as they are written.
3. In a title, use `{Comments.Name}` and `{Comments.Text}`.
4. Click a comment to show it. Click **Show none** to take it away.

Nothing is shown until you pick a comment: the first row is always empty. The picked comment
stays while new ones arrive. If a moderator deletes it or bans its author, it goes empty on
screen too. Only `{Comments.Text:all}` shows every comment without you picking it.

The last 1,000 comments are kept, up to 500 letters each. A picked comment older than that stays
on screen even if it is deleted, so take it away yourself. Pictures, badges and emotes are shown
as text or not at all. A lost connection is made again by itself.

- **Twitch** is read without an account, under the guest name that chat programs commonly use.
  Twitch does not document this, so it could stop working. You can log in instead with
  `ircs://name:oauth:TOKEN@irc.chat.twitch.tv/channel`; the token needs `chat:read`.
- **YouTube** gives each key a daily allowance, so Mixora asks every 10 seconds, or less often
  if YouTube says so. Make the key in the Google Cloud console, with the YouTube Data API v3
  turned on, and restrict it to that API.
- The show file keeps the key or token. Remove it before you give the file to someone.

## Move through the rows

- Click a row in the **Data** window, or use **Previous** and **Next**, also in the **Data** menu.
- Turn on **Next row by itself** to move on after a number of seconds. With **Loop**, the first
  row follows the last.

Shortcuts, triggers and other programs can do this with the API's
[`next_data_row`](../api.md#data-sources).

The show file keeps where a table comes from, not its rows. It also keeps a password that is
part of a web address, so be careful who you give the file to.
