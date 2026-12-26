# Databases

A `.sql` file (or `.redis`) can run against MySQL, MariaDB, PostgreSQL or Redis.
A line over its text has the connection and the database; the results are under
the text, as wide as the file. `Shift+Esc` gives the file the whole window.

## Running

- `Ctrl+Enter`: the selection, else the statement at the cursor.
- `Ctrl+Shift+Enter`: the whole file, after saying how many statements it is.
- `Ctrl+F2`: stop. The rows read so far stay.
- `:name` in a statement is asked for before it runs, and goes in as a literal.
- Explain shows the plan of the statement at the cursor.
- `Ctrl+Alt+L` lays out the selection's statements, else the file's. Only spacing
  changes: a statement it could not lay out otherwise stays as written.
- An `UPDATE` or `DELETE` with no `WHERE` is asked about first. Everything else
  runs as written.

The editor completes tables, columns (by alias too), functions and keywords, and
after `JOIN` offers the whole condition from the foreign keys. A file with a database
chosen that has not connected yet reads the schema when you start typing: as kept from
before, else from the server.

`Ctrl+B` on a table or a column shows the table in the Database panel, its columns, keys
and indexes under it; Show table DDL (a right click) has what creates it.

Under the text: **Output** (what ran, how long, what failed), **History**, and a tab for
each result.
A pinned result stays when the next statement runs, and the new one opens after it.
It remembers its connection and database: once the file is on another, it can be
read, copied and exported as loaded, but nothing of it is run or saved there.

History keeps the latest 1000 statements in a file only you can read. It can be
cleared by statement, by connection or whole, and a removed connection takes its
history along. Statements that set a password run but are not kept.

## Scratch files

The Scratch menu makes `.sql` files of no project, on the file's connection, and lists
the latest. They are kept with the app's data, readable by you only, and stay out of
git. One can be renamed, moved into the project or deleted. A file closed with nothing
in it goes at once. One neither opened nor changed for 90 days, and in no task's tabs,
goes to the system's trash; where there is no trash it stays.

## Results

A result holds at most 10,000 rows; the arrows read the next ones, and a sort of a
result cut at that limit is asked of the server. **of ?** beside the page counts all the
rows, when clicked: on a large table that takes the server a while. Filter opens a
`WHERE` line over the rows (a table's own tab always has it): Enter applies it on the
server; the rows there and what you typed stay if it refuses, with why. Export copies
or saves CSV, TSV, JSON, Markdown or `INSERT`s; saving a result cut at the limit runs a
statement that only reads again and streams all of its rows to the file. The **⋯** menu
has the rest: a search through the rows here, one row a field a line, a result kept
when the next statement runs, and which columns show.

A double click shows a value whole, JSON laid out on request. A value can be changed
where the server says which table and column it reads and that table's primary key
is in the result: not an expression, a view or a `UNION`. Changes wait, marked, until
Save shows their `UPDATE`s, then keeps all of them or none. Escape leaves a cell as it was.

Tx: Manual keeps nothing until Commit. Closing a file asks first when a transaction
is open or changes wait. A connection that dropped while idle is made again before
the next statement; with a transaction open, that statement is not sent.

## Database panel

The Database panel (Alt+5) lists the connections by name, development ones first,
production ones under a red heading. One opened lists its databases, those the server
keeps for itself folded under **System**; a database opened, its tables, views and
routines; a table opened, its columns, indexes and foreign keys, both ways. Each is read
on opening, on a connection of its own, and what was already read for a file's
completions comes from there; Refresh reads the open ones again, and a file that read its
database again shows here too.

An arrow opens a line, a click selects it, a double click goes into it: a table's rows,
what a connection or a database holds. With the keyboard, ↑ ↓ go over the lines, → and ←
open and close, Enter goes in. The mark that comes under the pointer on a connection or a
database opens a console, a scratch file on it.

The search looks through connections, databases, tables and, from three letters, columns:
of what is open here, and of every database read before, its connection closed or not.
Search everywhere (Shift twice) finds the same tables under **Tables**.

A table's rows open in a tab of its own, 500 a page, by its primary
key: the same table opened again is the same tab, read anew. Its cells change, filter,
sort and export as any result's do. After a restart the tab waits for **Read rows** and
connects to nothing by itself. A right click has the rest: a console on a table, its DDL,
a CSV file into it, and for a connection Edit, Duplicate, Remove and, on production,
whether it takes changes.

The gear opens Settings, Databases. Import from DataGrip is there, and in the panel while
it has no connection.

A connection is listed in every project, or, by **Listed in** in its form, in some spaces or
some projects alone. In the others the panel, the choice of a connection for a file and
Search everywhere leave it out, under a line at the end: *2 more from other projects* shows
them. It only sorts the lists: a file that is on such a connection stays on it, and an agent
may ask for it as for any other. One whose spaces or projects are all gone is listed
everywhere again.

## Redis keys

Of a Redis connection the panel lists the databases with keys, each with how many; the rest
are folded under **Empty**. Keys are folded by the colons of their names (`user:` → `1`, `2`),
a thousand at a time: **More keys** at the end reads on, and a `+` after a folder's number says
that more may be unread. They are read with `SCAN`, which does not hold the server up.

The search asks the server itself, in every database with keys of the Redis connections that
are open: `user:*` is a pattern as Redis has them (`*`, `?`, `[ab]`), any other words are found
anywhere in a name, in either case.

A key opens in a tab of its own, under its name: its type, when it expires, its size, and its
value. A string is edited in place and saved with **Save** or `Ctrl+S`, and lives as long as it
did; a field of a hash, an item of a list, a member of a set or a sorted set is changed by a
double click, added by **+ Add**, removed by its right click, a stream's entries only removed;
500 are read at a time. A click on when it expires sets that: seconds, `15m`, `2h`, `7d`, or
nothing for a key that stays. **Delete…** deletes the key. On production each of these asks
first, with the commands it sends, as a statement does. A change is made only while the server
still has what the tab shows: if another client was first, the tab says so and nothing is
written. A name or a value that is no text is shown as `redis-cli` writes it, and a string of
over 512 KB by its beginning; these, and the types of modules, are changed in a console.

## Connections

Settings, Databases, or the connection's menu in a file. What is changed there is kept at
once, not at Settings' Save. They are kept in
`connections.json` next to the app's state, readable by its owner, and never in a
project. **Duplicate…** (there, in that menu, and by a right click in the Database panel)
opens the form filled in as another connection, to change only what differs: its
password is copied too on Save, unless you type another. Passwords are in the system's keyring, under `ideae: <connection>`: out of files,
backups and git, but any program of your user can ask for them while you are logged
in. Import from DataGrip brings data sources and their SSH settings, not their
passwords: DataGrip's own, and those added to a project in any JetBrains IDE (its
`.idea`), for the projects the IDEs opened lately and ideae's. **Look in a folder…**
adds the projects in a folder and under it, four levels down and 20,000 folders at
most, for older ones.

A URL pasted at the top of the form (`postgres://user:password@host:5432/database`,
`mysql://`, `redis://`, `rediss://`, or a `jdbc:` one) fills the fields under it. What is
seldom changed (agents, color, encryption) is folded under them. The form does not close
at a click beside it, and Escape asks before it drops what you changed.

### Where a password is

**Password** in a connection's form says where its password is, each connection its
own, so how finely they are kept apart is yours (a vault or a file for a space, a
project, production, a connection):

- **Keychain** (Credential Manager, Keyring): kept by ideae in the system's keyring,
  as above.
- **1Password**: a secret's reference, `op://vault/item/field` (in 1Password, the
  arrow of a field: **Copy Secret Reference**), read with 1Password's CLI, `op`, which
  its app lets in (its settings, Developer: integrate with the CLI). One call of `op`
  goes at a time, with every connection read at once, as an agent's query on several:
  its app asks once for them all; those read while it goes wait for the next, together.
- **KeePass**: a `.kdbx` file and an entry in it (its groups, then its title), read
  with the file's master password. It is asked once for the connections read together,
  and while it is asked, every other read of that file waits for the same answer: one
  question a file, never two. Given, the file stays open for 10 minutes (Each time, 5,
  10, 15, 30 minutes, 1 or 2 hours, or Manual, in Settings, Databases): its master
  password held in memory, never written, and the file read again each time, so what
  KeePass changed in it is seen at once. The title bar says until when it is open, and
  a click locks it; production's Lock and quitting lock it too; time asleep counts. A
  master password that is not right is not held. A file that also needs a key file, or
  has no master password, is not read.

A password from 1Password or KeePass is not stored by ideae: it is read from there
each time a connection is made, and an open connection holds it only while it is
open. One that cannot be read is told so, with the store's words.

Nothing is asked for what you did not do: the schema read for completions as you type
in a `.sql` file, before it connects, is read only if no question would come (1Password
always asks, a KeePass file asks while it is not open); otherwise it comes once you
connect. A question comes for Run, Test, a connection opened in the panel, an agent's
query you run.

A connection moved from the keyring to a store keeps its password in the keyring until
the store gives it: Save reads it at once, as Test does, and asks the store's question
then; read, the keyring's is deleted. Not read (a reference that is not right, a
question not answered), it stays, you are told why, and it goes the first time the
reference is read.

## Production

A connection's profile is **Development** or **Production**. On a production connection
what reads runs at once: Test, the panel, the schema, a table's rows, a `SELECT`, an
export. Its session is read-only for the server too (`BEGIN READ ONLY` around
each statement in PostgreSQL, `SET SESSION TRANSACTION READ ONLY` in MySQL and MariaDB), so a function
that writes from inside a `SELECT` is refused by the server. Redis has no such mode: only
commands known to read run.

What changes something is asked first, with the statements shown as they will run; so is
anything not recognised as reading. **Run** takes a click, not Enter, and that connection
alone then takes changes without asking for 10 minutes (5, 10, 15 or 30, 1 or 2 hours, or
Manual, in Settings, Databases); the title bar says until when, and a click locks it; with several unlocked, a click lists
them, to lock one or all;
time asleep counts. The connection's mark over a file says `read-only` or `writable
until…`, and a click on it turns it. Locked again, the session refuses a write, saved
cells, an import and the Commit of a transaction that wrote; a Rollback always runs.
A function in a `SELECT` may write too: PostgreSQL is asked whether the open transaction
did, and on MySQL, which does not tell, one with only reads waits for a Commit as well.

Removing a connection asks, and so does making a production one a development one.

It keeps a statement from going to production by mistake, yours or of a file left
open; an agent cannot unlock it nor answer its question (it can only ask you to run a
statement, below). It is no secret: the connection's password is in the keyring like
any other.

## Agents

A connection's **Agents** is **Not allowed** (as it comes) or **May ask**. Then a task's
agent, through ideae's MCP server, sees the connections that may be asked for
(`databases`: name, kind, default database, whether production, whether masked; no address, no login)
and asks you to run one statement on one of them, or on several at once — tenants, as
connections or databases of one (`run_sql`, at most 20): a statement that reads
(SELECT, WITH, SHOW, EXPLAIN, DESCRIBE), one at a time. Refused before you are asked: one
that changes data or writes somewhere, at any depth (a `DELETE` in a `WITH`, `FOR UPDATE`,
`EXPLAIN ANALYZE` of a write, `SELECT … INTO`); one that calls a function that does more
than read (ends sessions, reaches another server or the server's files, takes a lock that
outlives it: `dblink`, `pg_terminate_backend`, `pg_read_file`, `lo_import`, `LOAD_FILE`,
`GET_LOCK`…, by name and by family: `pg_ls_…`, `pg_logical_…`, `pg_create_…` and `pg_copy_…`
(a replication slot outlives the rollback), `lo_…`); a locking read
(`FOR SHARE`); and whatever a server could read as more than one statement or otherwise than
ideae reads it — a `;` anywhere but at its end, a backslash before a quote, a `\r` alone, a
control or invisible character, MySQL's and MariaDB's `/*! … */` and `/*M! … */`, Postgres's
`$$ … $$` and `U&"…"` (write `chr(59)` for a `;` in a string). No list of functions is whole,
and on MySQL a statement of another kind commits before it runs: the wall is the connection's
login, which for agents had best only read (on Postgres a role with `pg_read_all_data`, on
MySQL a user with `SELECT` alone). The
question is a card over the asking agent's tab, which it holds alone, its keys too (the rest of
the window is yours meanwhile; a proposed task asks so too), with where it is to run — its connection as it is now, its server's address
too — and the statement exactly as it runs, **Run** or **Decline**; of several, each has a box
to leave it out (**Run on 3 of 4**). Until then the task waits in Needs you, and you are told
unless that tab is before you (while presenting, at its end); a task out of view has the
agent's tab put in front for when you come. The same query asked again takes its waiting
place, another is refused until it is answered; one its agent gives up on (its call
cancelled, the agent gone) is taken away. Run, it
goes to each in turn on a connection of its own in a read-only transaction rolled back
after, stopped after two minutes, and the agent gets the first 200 rows of each, a line
each, long values cut, in a block per target with its error if it failed — an error on the
way there without its addresses and logins. On production, Run unlocks it for this task's
agent queries alone, for production's minutes — your SQL files, the panel and other tasks stay
locked; each query is still shown first — told in a red bar over the agent's tab with **Lock**,
which locks it again and stops those running on production; Lock production by hand, or its
time running out, does the same for every task. Pausing or closing the task answers a waiting question so, stops its
running queries where they are and locks production for it again (the server's own limit of two minutes stands too: MySQL's and MariaDB's, Postgres's). The tools are listed
to every agent: one at work sees a connection as soon as it is opened to agents (one started
before ideae had these tools, once restarted). Names are told apart by the agent as written,
so two connections open to agents under one name are refused until one is renamed. Redis is
not open to agents: its form has no Agents.

What an agent is told goes on to its model's servers. So a connection open to agents has
**Personal data**: **Masked** (production's own, unless you say otherwise) or **As it is**
(the others'). Masking keeps a person's data from going there by the way, in queries as
they are written; it is no wall against an agent set on getting round it (a function over a
column, an encoding), which you see in the statement before you run it.

Masked, a column of a person's data is told whole as `MASKED:` and a token, by the table's
column it reads or the name the query gives it (an alias does not hide it). **Masked
columns** lists them: names or patterns with `*`, case and `_` aside (`first_name`,
`firstName`), at first names of people and parties, emails, phones, birth dates,
addresses, documents, IBANs, cards' numbers, IP addresses, passwords and tokens, and ISO
20022's elements of a party (`Nm`, `PstlAdr`, `CtctDtls`, `PrvtId`, `DbtrAcct`,
`CdtrAcct`…); and its server's own tables that hold values of others or passwords: on
Postgres `pg_stats`' values, on MySQL `COLUMN_STATISTICS`' histograms and `mysql.user`'s
`authentication_string` (and the hash `SHOW CREATE USER` writes, its result masked whole; the one after `IDENTIFIED` in `SHOW GRANTS` of MariaDB and of MySQL before 5.7). Left as it comes, the list is its kind's, and follows the
connection made another kind; once changed it is yours. A server's lists of its own
sessions (`client_addr`, `Host`) are its clients' machines, no person's, and told as they
are. A name that ends as a key, a time, a flag or a kind
(`address_id`, `email_verified_at`, `phone_verified`, `token_type`) is not masked by a
pattern that does not end so too (a word of the name: `email_account` is masked).
`table.column` is one table's, of any schema or database; `schema.table.column` one schema's
(Postgres) or database's (MySQL) — Postgres tells no schema of a table in its search path, so
there it masks one of any schema, and leaves one out (`!`) only where the schema is told;
`!table.column` leaves one out (`!currencies.name`). A column of an expression is masked
whole where its own item of the list names a person's column (`first_name || ' ' ||
last_name AS client`, `payload->>'firstName'`, `phone::bigint`), unless it counts or
measures as a whole (`count(email)`, not `substr(iban, 1, length(iban) - 4)`, nor `sum` or
`avg`, which of one row are its value) or is a flag (`email IS NULL`); a status or a time of
a query that only filters by an email is told as it is. Where its item is not its own — the
list has a `*`, or the column comes through a CTE, a subquery or another branch of a `UNION`
— and the statement names a person's column, it is masked unless it is no person's: a status
(a word in capitals with `_` or a digit, or a common one: `COMPLETED`, `PENDING`…; a word in
capitals alone could be a name), a time of a day (midnight is a date's), an amount, a uuid, a
count of up to six digits (a date alone and longer digits are masked). A
plan (EXPLAIN) is told as it is, and so is SHOW but for another session's statement; a
table's row whole (`SELECT c FROM clients c`) is masked; other numbers as they are (an id is
no card); bytes whole. A view's column reads as the view's own, on Postgres
even a column it only renames: name it in the list if it holds a person's data.

The same names mask, in any text: what is under such a key in JSON (escaped in a string of
other JSON too, a Python dict, a Ruby hash), the text of such an element in XML and of all
within it (escaped as `&lt;Nm&gt;` or `\u003cNm\u003e` too), and the value after it in
`key=value` or `key: value` (a form's body, a query string, a log's line to its end or its
next key, `c.name = 'O''Brien'`). JSON and XML are read as they come, inside other text and
cut short too, and XML in JSON with its slashes escaped (`<\/Nm>`). Anywhere, an email (`%40`
too, any script), an IBAN (mod 97 checked), a card's number (Luhn checked) and a phone
written with its `+` are masked. Another session's statement (`pg_stat_activity.query`,
`SHOW PROCESSLIST`'s `Info`, read through `left(query, 200)` or a CTE too) keeps its words
and Postgres's quoted names, its quoted values masked but for a status, a uuid, a long hex,
an amount and a time of a day, as above — a date alone could be a birth; a
server's error keeps the names it quotes, the value it quotes masked, and names no login or
machine.

A token is a keyed hash of the value, the same for the same value (an email's case aside):
rows can still be told apart and matched, but the key stays on this machine (`mask.key`
next to the state; one that cannot be read is never replaced, and nothing masked runs until
it can), so a guess hashed elsewhere matches nothing. An agent can still have a
value of its own told as a token (`SELECT 'Ann' AS first_name`) and so learn what a token of
few values (a name, a birth date) stands for. An IBAN keeps its country and check digits
(`LT12-MASKED:…`), a card its first six and last four digits. A token cannot be used in a
statement: an agent filters and joins by ids. A query waiting for you runs with its
connection as it is when you press Run (masked if it was when the agent asked; not at all if
it was made another kind since), and the question shows it so. Masking an answer of 200 rows takes a millisecond; one of
200 payloads of 90 KB a fraction of a second, off the window's thread.

A connection is direct, or goes through a **bastion**, set up once and chosen for
as many connections as go through it. A bastion is reached with your own `ssh`: its
keys, agent, `known_hosts` and `~/.ssh/config` apply. A key with a passphrase has to
be in `ssh-agent`, and a host key has to be known: connect once in a terminal.

Encryption: **Prefer** (the default) is encrypted when the server can do it,
**Require** always, without checking the certificate, **Verify** also checks it,
against a CA file or the public authorities, **Off** never. Through a tunnel, Verify
checks the name of the database for PostgreSQL, only the signer for MySQL, and is
not available for Redis.
