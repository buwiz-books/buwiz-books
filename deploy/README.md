# The Books server

One Ubuntu 24.04 server on Amazon runs two copies of Books: a **test copy** and the **live copy**. Each has its own database, database logins, files and secrets.

## How a new version gets there

1. A merge to `main` passes CI, and the `Release` workflow builds it for the server.
2. The test copy installs it within a minute or so. The server fetches each version from this repository's releases, so GitHub needs no key to the server, and no login port is open.
3. Somebody checks the test copy and starts the **Release to live** workflow under *Actions* with the name of the version, such as `build-12`. `readlink /srv/books/test/current` and the newest release show it. When the repository variable `LIVE_RELEASES` is `auto`, this step happens by itself.
4. The live copy backs up, migrates and starts the version, but only after the test copy ran it. If the pages of a new version don't open, the version before it runs again, and the founders get an email. Migrations aren't undone.

A version that failed isn't tried again. After fixing the cause on the server, remove `/srv/books/<copy>/failed/<build>` to retry it.

If GitHub cancelled the *Publish* job of the newest merge because another one queued behind it, run that job again.

## Create the server

1. Verify the sending domain in Amazon SES, and ask for production access in that region. Until then, SES only sends to addresses that you verified.
2. Set the repository variable `RELEASES` to `on`.
3. Create a CloudFormation stack from [`aws.yml`](aws.yml) in the region where the server should run. It asks for the founders' and the sender's email addresses, and creates the server, its fixed address, its firewall and the backup bucket. The account needs a default VPC in that region. Turn on termination protection for the stack.
4. Point both web addresses at the `Address` that the stack shows, with an A record each. The server gets its certificates by itself. If you were later than an hour, run `sudo systemctl restart caddy`.
5. Merge something, or run the last `CI` of `main` again, to get the first version.
6. Create the first account at `/register` with a founder's address.

The server makes its own passwords and keys, in `/etc/books/test.env` and `/etc/books/live.env`. After changing one of these files, restart that copy: `sudo systemctl restart 'books-w*@live.service' books-reverb@live`.

Don't update the stack to change the server: a newer Ubuntu image in the template makes Amazon create a new, empty one. The old one and its disk are kept.

## Change its size

`free -m` on the server shows how much memory is available. When little is left, or the swap keeps growing, pick a bigger size. In the EC2 console: stop the server, choose *Actions > Instance settings > Change instance type*, pick another `t4g` type, and start it again. The site is closed for a few minutes; the data and the address stay.

## Look after it

Open a shell with *Connect > Session Manager* in the EC2 console.

```bash
sudo books live two-factor:reset person@example.com   # run a command of the app
systemctl list-units 'books-*'                         # what runs
journalctl -u books-web@live -n 100                    # what the web server said
journalctl -u books-release@live -n 50                 # what the last release did
```

To install changes to this folder, run `sudo git -C /opt/books-setup pull` and then `sudo /opt/books-setup/deploy/setup.sh`. It first waits until a release, a backup, a restore or a check that still runs is done.

## Backups

Every day at 2:30 in the Philippines, and before each new version, the live database with its totals, its uploaded files and its settings go to the backup bucket. They stay there for 35 days, and an expired or overwritten one can be recovered for 35 more. The server can add backups but not read or delete them, so somebody who breaks into it can't reach the old ones. If a backup fails, the founders get an email.

The settings in a backup include `APP_KEY`. Treat the bucket like the database itself.

To restore, download `database.dump`, `files.tar.gz` and `live.env` of one backup from the S3 console, or make a presigned link for each, put them in one folder on the server, and run:

```bash
sudo /opt/books-setup/deploy/restore.sh /path/to/folder
```

A backup, a release, a restore, a check and a setup never run at the same time: a restore refuses while another one runs, and the daily backup, a check and a setup wait. A release tries again a minute later. A release that isn't done after three hours, or a daily backup after six hours and 15 minutes with its wait, is stopped and counts as failed. A release that is stopped in another way, like by a restart of the server, is tried again, and one that is stopped when its version already runs is finished by the next run. A restore, a check and a setup are run by a person at the keyboard, who can stop them. The restore also refuses a `live.env` without an `APP_KEY`, or with other text than keys in it. It takes `APP_KEY`, `APP_PREVIOUS_KEYS` and, when the backup has them, the `WEB_PUSH_*` lines of the backup, so the phones of the restored database still ring. New push keys mean that every person adds every phone again. It updates the restored database to the version that runs now. The replaced database and files are kept, and the command prints their names, so you can remove them later.

A restore and a check load a backup with full rights in PostgreSQL, so only use backups from your own bucket.

### Check that a backup comes back

Do this once a month. Put `database.dump`, `totals.txt` and `totals.sql` of one backup in a folder on the server, and run:

```bash
sudo /opt/books-setup/deploy/restore-check.sh /path/to/folder
```

It restores the copy into a new database, counts again and removes that database, or prints its name if it can't. The live copy isn't touched. It needs free space for one and a half times the live database or the database in the backup, whichever is larger, plus the `max_wal_size` of PostgreSQL for the journal that a restore writes, and stops before it starts when there is less. The backup's size is in `totals.txt`; without it, the check says so and counts ten times the size of `database.dump`.

`Same` means that these are equal in the backup and in what came back:

- the number of rows in each table
- the number of posted entries of each business, and the sums of their debit and credit
- the number of stored papers in each column that holds them, and their size in bytes
- for each table, whether its row rules are on and forced
- the table, the name, the command and the roles of each row rule
- the table and the name of each trigger, and whether it is on

Nothing else is compared: not what is in the rows, not the text of a row rule or a trigger, and not `files.tar.gz` or `live.env`. When a line differs, the check shows it and ends with exit code 1. It ends with 1 too when it can't count the restored copy.

`totals.txt` is made in the same moment as the copy, and holds no names. `totals.sql` is how it was counted. The check always counts with the `totals.sql` that is installed on the server. When the one of the backup is another version, the check says so and ends with exit code 3, because lines can then differ for that reason. When it is missing, the check says that it cannot tell. If only the totals fail, the backup is still stored, without `totals.txt`, and the founders get one email that says why. They also get one when only `totals.sql` could not be uploaded. A new version that makes such a backup is still installed. Remove the folder afterwards.

## Check changes

`rehearse.sh` does all of this on a throwaway GitHub machine for each pull request that touches this folder: setup, releases, bad releases, a backup, its check and a restore.
