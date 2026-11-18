-- The sidebar place of each bot follows the account: pinned, hidden, and the one primary bot.
-- Unread stays on each computer, because each computer shows its own replies.

alter table public.bots
  add column pinned boolean not null default false,
  add column hidden boolean not null default false,
  add column is_primary boolean not null default false;

-- A user has at most one primary bot. Crew sends the primary row last, so a move of the star never has two at once.
create unique index bots_one_primary on public.bots (user_id) where is_primary;
