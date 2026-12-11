# Contributing

## Adding a model

The model list is `data/models.csv`, with one row per model repo.
[Section 11 of `models.md`](models.md#11-method-how-each-model-is-classified-and-how-to-add-one)
holds the rule for every column. A contribution must follow that section.

You can add a model in two ways:

- **With an agent.** Give the agent the Hugging Face repo id and tell it to
  follow section 11 of `models.md`. [`AGENTS.md`](AGENTS.md) gives agents the
  same instruction and lists the rules that are easy to get wrong.
- **By hand.** Follow the steps in section 11.10 of `models.md`.

### What a contribution must contain

1. One new row in `data/models.csv`, with every column filled by the rules in
   section 11.3.
2. The builds of the repo in `data/builds.csv` and their files in
   `data/files.csv`. Run `python3 tools/builds.py REPO` to write them. Do not
   edit those two files by hand.
3. The model added to the matching table in sections 1 to 4 of `models.md`.
4. The counts in sections 8 and 9 of `models.md` updated, as step 7 of section
   11.10 describes.

### Rules for the content

- **Scope.** Only text LLMs that are usable for coding or security work. Section
  11.1 gives the full rule.
- **Sources.** Take numbers from the Hugging Face API, with the requests in
  section 11.2. Do not copy numbers from another site.
- **Claims.** A refusal rate or benchmark score from a model card is the
  author's claim. Write it as a claim. Do not write that it is verified.
- **Verified publishers.** Mark a publisher `verified` only with the evidence
  that section 11.5 requires, and write the evidence in `verified_basis`.
- **Selections.** Leave `essential` empty and set `group_4tb` to
  `not in 4 TB set`. To propose a change to either selection, give your reason
  against the conditions in sections 11.7 and 11.8.

### Before you submit

Run the checks in steps 8 and 9 of section 11.10:

- `data/models.csv` parses, and every row has the same number of columns.
- Every `repo_url` answers on the Hugging Face API.
- Every link in `models.md` resolves.
- The 4 TB sum is within its limit.
- `cargo test --workspace` passes. The CSV files are compiled into the
  program, so a malformed file or a model without a build fails a test.

In the description of your change, state which checks you ran and which you
did not.

## Adding an engine

An engine goes into `data/engines.csv`, and the files it loads go into
`data/support.csv`. Section 11.12 of `models.md` gives the columns. Add a row only
for what the engine's own documentation states, and name that document in the
`source` column.

## Changing the method

If a rule in section 11 is wrong or unclear, change the rule in `models.md`
first. Then apply the new rule to every row in `data/models.csv`, so that all rows
follow the same method.

## Changing the code

[`docs/development.md`](docs/development.md) describes the project layout, the
checks to run, where a change goes, and how a release is published.
[`AGENTS.md`](AGENTS.md) has the rules for the code.

## Safety

Model files and model cards are untrusted input. Do not run scripts from a
model repo while you prepare a contribution. Section 10 of `models.md` explains
the risk for each file format.
