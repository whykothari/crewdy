-- Crew accounts: one profile for each user, and the list of bots that the user has in Crew.
-- Prompts and replies stay on the user's computer. No table keeps them.

create table public.profiles (
  id uuid primary key references auth.users (id) on delete cascade,
  display_name text check (char_length(display_name) <= 60),
  plan text not null default 'free',
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);

create table public.bots (
  user_id uuid not null references auth.users (id) on delete cascade default auth.uid(),
  bot_id text not null check (bot_id ~ '^[A-Za-z0-9]{1,40}$'),
  host text not null check (host in ('Dot', 'Grok Bot')),
  name text not null check (char_length(name) between 1 and 60),
  alias_name text check (char_length(alias_name) <= 60),
  voice text check (char_length(voice) <= 80),
  speed real check (speed between 0.5 and 2.0),
  updated_at timestamptz not null default now(),
  primary key (user_id, bot_id)
);

alter table public.profiles enable row level security;
alter table public.bots enable row level security;

create policy "Users read their own profile" on public.profiles
  for select to authenticated using ((select auth.uid()) = id);
create policy "Users change their own profile" on public.profiles
  for update to authenticated using ((select auth.uid()) = id) with check ((select auth.uid()) = id);
-- Only the server sets the plan.
revoke update on public.profiles from authenticated;
grant update (display_name) on public.profiles to authenticated;

create policy "Users read their own bots" on public.bots
  for select to authenticated using ((select auth.uid()) = user_id);
create policy "Users add their own bots" on public.bots
  for insert to authenticated with check ((select auth.uid()) = user_id);
create policy "Users change their own bots" on public.bots
  for update to authenticated using ((select auth.uid()) = user_id) with check ((select auth.uid()) = user_id);
create policy "Users remove their own bots" on public.bots
  for delete to authenticated using ((select auth.uid()) = user_id);

create function public.touch_updated_at() returns trigger
language plpgsql set search_path = '' as $$
begin
  new.updated_at = now();
  return new;
end;
$$;

create trigger profiles_touch before update on public.profiles
  for each row execute function public.touch_updated_at();
create trigger bots_touch before update on public.bots
  for each row execute function public.touch_updated_at();

-- Each new user gets a profile.
create function public.create_profile() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
  insert into public.profiles (id) values (new.id);
  return new;
end;
$$;

create trigger on_auth_user_created after insert on auth.users
  for each row execute function public.create_profile();
