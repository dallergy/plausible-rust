defmodule Plausible.IngestRepo.Migrations.AdoptRustRewriteEvents do
  @moduledoc """
  Databases created by the short-lived Rust rewrite of this fork keep
  events and sessions in tables named `events` and `sessions` (with
  `meta_keys`/`meta_values` columns). Copy them into the CE tables and
  keep the originals as `events_rust_backup` and `sessions_rust_backup`
  (drop those by hand once the dashboard looks right).

  Does nothing on any other database.
  """
  use Ecto.Migration

  @events_columns ~w(site_id timestamp name hostname pathname user_id session_id referrer
    referrer_source click_id_param utm_medium utm_source utm_campaign utm_content utm_term
    country_code subdivision1_code subdivision2_code city_geoname_id screen_size
    operating_system operating_system_version browser browser_version scroll_depth
    engagement_time acquisition_channel)

  @sessions_columns ~w(site_id session_id user_id hostname start timestamp duration
    entry_page exit_page exit_page_hostname pageviews events referrer referrer_source
    click_id_param utm_medium utm_source utm_campaign utm_content utm_term country_code
    subdivision1_code subdivision2_code city_geoname_id screen_size operating_system
    operating_system_version browser browser_version acquisition_channel)

  def up do
    execute(fn ->
      if rust_table?("events") and rust_table?("sessions") do
        adopt()
      end
    end)
  end

  def down, do: :ok

  defp rust_table?(table) do
    %{rows: [[exists?]]} =
      repo().query!(
        """
        SELECT EXISTS (
          SELECT 1 FROM information_schema.columns
          WHERE table_schema = current_schema() AND table_name = $1
            AND column_name IN ('meta_keys', 'entry_meta_keys')
        )
        """,
        [table]
      )

    exists?
  end

  defp adopt do
    repo().query!(
      """
      SELECT plausible_ensure_partitions(
        COALESCE((SELECT min(start) FROM sessions), now())::date, 3)
      """,
      [],
      timeout: :infinity
    )

    events_cols = Enum.map_join(@events_columns, ", ", &~s("#{&1}"))
    sessions_cols = Enum.map_join(@sessions_columns, ", ", &~s("#{&1}"))

    repo().query!(
      """
      INSERT INTO events_v2_raw (#{events_cols}, "meta.key", "meta.value")
      SELECT #{events_cols}, meta_keys, meta_values FROM events
      """,
      [],
      timeout: :infinity
    )

    repo().query!(
      """
      INSERT INTO sessions_v2_raw (#{sessions_cols}, is_bounce, sign, "entry_meta.key", "entry_meta.value")
      SELECT #{sessions_cols}, is_bounce::int, 1, entry_meta_keys, entry_meta_values FROM sessions
      ON CONFLICT DO NOTHING
      """,
      [],
      timeout: :infinity
    )

    repo().query!("ALTER TABLE events RENAME TO events_rust_backup")
    repo().query!("ALTER TABLE sessions RENAME TO sessions_rust_backup")
    repo().query!("ANALYZE events_v2_raw")
    repo().query!("ANALYZE sessions_v2_raw")
  end
end
