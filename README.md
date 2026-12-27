# Telegram job bot

Reads job channels in Kurdistan, keeps the jobs in Erbil and Sulaymaniyah, tags each one by
profession and posts it to our channel. It also makes picture posts for Instagram and TikTok.

## What it does

- Removes the names, links and hashtags of the channels it reads. The employer's own contact
  details stay.
- Skips jobs it has already handled in the last 14 days, also after a restart and also when
  another channel posts the same job.
- Asks Gemini for the profession, from a fixed list of tags
  ([category.rs](src/features/job_processor/domain/category.rs)). Answers are saved, so the same
  text is never paid for twice.
- Sends unclear jobs to the admin group. Nothing unclear reaches the channel by itself.
- Once a day, posts pictures with the jobs of one profession.

## Admin group

| Write | What happens |
|---|---|
| `#Sales` as a reply to a job | Publishes it with that tag. Several tags work too. |
| `#skip` as a reply | Drops the job |
| `/post` and then any text | Makes a picture and posts it to the channel and every connected account |
| `/digest` | Makes today's picture post now |
| `/status` | Shows what is connected and the last 24 hours |

## Run it

1. Copy `.env.example` to `.env` and fill it in.
2. The first start asks for the code Telegram sends you, so run it once in a terminal:
   `docker compose run --rm bot`. Stop it with `q` and Enter.
3. After that: `docker compose up -d --build`.

The login, job history and images are in the `bot_data` volume. Whoever has the `.session` file
can use the Telegram account, so never commit or share it.

## Instagram

Needs a professional (business or creator) Instagram account and a Meta app with the Instagram
product. In the app's "API setup with Instagram login", add the account and generate a token
with `instagram_business_basic` and `instagram_business_content_publish`. Put the token and
the account's `user_id` in `.env`. The bot renews the token by itself.

Instagram downloads the pictures from the bot, so `PUBLIC_BASE_URL` must be a public https
address that leads to port 8080.

## TikTok

TikTok does not accept tools that only post to their owner's account, and unapproved apps can
only post privately. So the bot sends the finished pictures and caption to the admin group, and
a person uploads them.

## Launch pictures

`cargo run --release --bin launch_posts -- <channel> launch` makes the four launch posts in
both sizes. The captions are in `launch/captions.md`.
