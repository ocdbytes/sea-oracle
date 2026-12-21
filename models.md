<!-- agent-generated: Claude Code (claude-fable-5-2), 2026-12-11 -->

# Open-weight uncensored models for coding and security research

> **Agent-generated file.** An AI agent (Claude Code, model `claude-fable-5-2`)
> wrote this file on 2026-12-11 from Hugging Face and GitHub API responses and
> from model cards. The agent ran no benchmarks. "How to read this file" below
> says which statements were checked and which are quoted from authors.
> `data/models.csv` is generated from the same data. It also holds the 4 TB selection
> (`rank_4tb`, `group_4tb`, `why_4tb`) and the `essential` flag, which are not
> repeated here.
>
> The five CSV files are in the `data` folder.
>
> **To download models:** `sea-oracle download`. Section 13 explains what
> it fetches and where the files go.
>
> **To add a model:** give an agent the repo id and point it at
> [section 11](#11-method-how-each-model-is-classified-and-how-to-add-one).
> That section holds every rule used to fill `data/models.csv`, `data/builds.csv`,
> `data/engines.csv` and `data/support.csv`.
>
> **To see what a machine can run:** `sea-oracle analyse`. Section 12
> explains the memory rules it applies.

Snapshot date: **2026-12-11**. Text LLMs only (no image, audio, or embedding models).

## How to read this file

- **Verified by me (Hugging Face API, 2026-12-11):** the repo exists, its download
  count, likes, licence tag, `base_model` tag, gating status, and file sizes.
- **Model-card claim (not verified by me):** every refusal rate, benchmark score,
  and method description. These are quoted from the author's own card.
- **My inference:** the "Shortlist" section and the ordering inside each table.
  I ran no benchmarks. Ordering uses popularity, how clearly the card documents
  the method and its measurements, and how recent the base model is.
- Sizes are GiB as reported by the API. For Qwen4-35B-A3B builds the file is
  larger than a normal 35B model because the repo also stores a per-layer n-gram
  lookup table (cards call it "PLE" or "Engram", about 20B parameters). I did not
  measure VRAM needs for any model.
- Download counts in the tables below are for the **last 30 days** (the API's
  `downloads` field). `data/models.csv` has both the 30-day and the all-time count.
  Likes are a better signal than downloads when the two disagree by a large factor.

## Shortlist (my inference)

| Hardware | Security research | Coding, general uncensored |
|---|---|---|
| ≤ 12 GB VRAM | [sergiogmn/Inkling-2-Mini-Cyber-GGUF](https://huggingface.co/sergiogmn/Inkling-2-Mini-Cyber-GGUF) (10.7 GiB build), [Cyber-Ornith-1.5-9B](https://huggingface.co/mradermacher/Cyber-Ornith-1.5-9B-OBLITERATED-i1-GGUF) | [AtomicChat/Inkling-2-Mini-Uncensored-GGUF](https://huggingface.co/AtomicChat/Inkling-2-Mini-Uncensored-GGUF), [Ornith-1.5-9B-uncensored](https://huggingface.co/mradermacher/Ornith-1.5-9B-uncensored-GGUF) |
| 16–24 GB VRAM | [sergiogmn/Qwen4-35B-A3B-Cyber-GGUF](https://huggingface.co/sergiogmn/Qwen4-35B-A3B-Cyber-GGUF), [philbert440/Qwen3.8-27B-Uncensored-Cyber-GGUF](https://huggingface.co/philbert440/Qwen3.8-27B-Uncensored-Cyber-GGUF), [Cyber-Tiel-Coder-35B-A3B](https://huggingface.co/peculiar-ragdoll/Cyber-Tiel-Coder-35B-A3B-GGUF-MTP) | [AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF](https://huggingface.co/AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF), [SC117/Qwen4-35B-A3B-abliterated-UD-GGUF](https://huggingface.co/SC117/Qwen4-35B-A3B-abliterated-UD-GGUF), [JonathanColetti/Qwen3.8-27B-Uncensored-GGUF](https://huggingface.co/JonathanColetti/Qwen3.8-27B-Uncensored-GGUF) |
| 64–96 GB | — | [SC117/Qwen3.8-Flash-Next-GSQ-RCO-abliterated-GGUF](https://huggingface.co/SC117/Qwen3.8-Flash-Next-GSQ-RCO-abliterated-GGUF), [llmfan46/Qwen3-Coder-Next-Uncensored-Heretic-GGUF](https://huggingface.co/llmfan46/Qwen3-Coder-Next-Uncensored-Heretic-GGUF) |
| 128–256 GB | [SyndicateLabs/GLM-5.3-Flash-CYBERSECURITY-GGUF](https://huggingface.co/SyndicateLabs/GLM-5.3-Flash-CYBERSECURITY-GGUF) | [AtomicChat/DeepSeek-V4.1-Flash-1017-Uncensored-GSQ-RCO-GGUF](https://huggingface.co/AtomicChat/DeepSeek-V4.1-Flash-1017-Uncensored-GSQ-RCO-GGUF), [Abiray/…-Uncensored-GSQ-RCO-Coder-GGUF](https://huggingface.co/Abiray/DeepSeek-V4.1-Flash-1017-Uncensored-GSQ-RCO-Coder-GGUF) |
| Multi-node | [dealignai/GLM-5.3-CYBERSECURITY-FP8](https://huggingface.co/dealignai/GLM-5.3-CYBERSECURITY-FP8) | [mrfakename/Ergo-Abliterated](https://huggingface.co/mrfakename/Ergo-Abliterated), [OpenUncensored/Ergo-Uncensored](https://huggingface.co/OpenUncensored/Ergo-Uncensored) |

The hardware tiers are rough. Where a builder labels a build for a card size
(sergiogmn's "12 GB card" build, Mia-AiLab's 12GB/16GB/24GB builds) I used that
label; otherwise I used file size.

Reasons for the top picks:

- **Qwen4-35B-A3B derivatives** have the newest base (released 2026-12-03,
  Apache-2.0) and the most community activity. They are also one week old:
  several cards already list fixes (an upstream MTP weight update on 2026-12-07,
  and a "V2 postmortem" on the synthetic0x build). Expect more revisions.
- **sergiogmn/Qwen4-35B-A3B-Cyber** is the only card I read that says the refusal
  direction was made orthogonal to the top coding components before removal,
  which targets your exact use case (security work without losing coding skill).
- **JonathanColetti/Qwen3.8-27B-Uncensored** has the most careful card: it says
  refusals are "substantially reduced, not eliminated" and gives perplexity
  baselines against the unmodified model.

## 1. Security-tuned and uncensored

These are edited or fine-tuned specifically for offensive-security, red-team, or
vulnerability-research prompts.

### Runs on one consumer GPU

| Model | Base | What the card says | File sizes (GiB) | Downloads / likes | Licence |
|---|---|---|---|---|---|
| [sergiogmn/Qwen4-35B-A3B-Cyber-GGUF](https://huggingface.co/sergiogmn/Qwen4-35B-A3B-Cyber-GGUF) (full weights: [sergiogmn/Qwen4-35B-A3B-Cyber](https://huggingface.co/sergiogmn/Qwen4-35B-A3B-Cyber)) | Qwen4-35B-A3B | Rank-2 directional edit on 84 of 1,466 tensors, layers 8–36. Refusal axes orthogonalized against the top 3 coding principal components. Vision encoder untouched. MLX builds linked from the card. | Q3_K_M 26.6, IQ4_XS 29.7, Q4_K_M 30.6, Q5_K_M 36.8, Q6_K 40.8, Q8_0 55.2. "12 GB card" build: 14.5 + 20.3 table shard | 264k / 340 | apache-2.0 |
| [Blackfrost-AI/Cyber-Frost-35B](https://huggingface.co/Blackfrost-AI/Cyber-Frost-35B) | Qwen4-35B-A3B | "Domain Weight Modified" build with 310 merged LoRAs. Claims HumanEval 96.34%, SecEval 96.67%, 10/10 on its own Cyber-10 set, 75.4% non-refusal on a 443-prompt set. | BF16 106.6. Quants: [Mia-AiLab EXL3 16GB](https://huggingface.co/Mia-AiLab/Cyber-Frost-35B-EXL3-16GB) (52.1 total), [freakyskittle GGUF](https://huggingface.co/freakyskittle/Cyber-Frost-35B-GGUF) | 2.0k / 391 | apache-2.0 |
| [philbert440/Qwen3.8-27B-Uncensored-Cyber-GGUF](https://huggingface.co/philbert440/Qwen3.8-27B-Uncensored-Cyber-GGUF) | Qwen3.8-27B | "v3 recipe" dated 2026-12-01: an aggressive abliteration plus a cyber-specific residual edit on layers 20–55. Claims GPQA Diamond 88.4% (v2 scored 63.1%). | Q4_K_M 17.7, Q5_K_M 19.8, Q6_K 22.1, Q8_0 26.6 | 670k / 90 | apache-2.0 |
| [cyjin-yl/Qwen3.8-27B-Uncensored-Cyber-agentic-imatrix-GGUF](https://huggingface.co/cyjin-yl/Qwen3.8-27B-Uncensored-Cyber-agentic-imatrix-GGUF) | philbert440 model above | Same weights, requantized with an importance matrix from agentic-coding traffic. Last modified 2026-08-20, so it predates philbert440's v3 recipe (my inference from the dates). | IQ4_XS 15.0 (15.4 with MTP) | 442k / 272 | apache-2.0 |
| [peculiar-ragdoll/Cyber-Tiel-Coder-35B-A3B-GGUF-MTP](https://huggingface.co/peculiar-ragdoll/Cyber-Tiel-Coder-35B-A3B-GGUF-MTP) | [Huihui-Ornith-1.5-35B-A3B-abliterated](https://huggingface.co/huihui-ai/Huihui-Ornith-1.5-35B-A3B-abliterated) | Abliterated version of the Tiel-Coder agentic-coding build. Non-MTP GGUF and MLX builds linked from the card. | 11.8 (Q2_K_XL) to 36.2 (Q8_K_XL); Q4_K_M 21.0 | 1.12M / 442 | mit |
| [sergiogmn/Inkling-2-Mini-Cyber-GGUF](https://huggingface.co/sergiogmn/Inkling-2-Mini-Cyber-GGUF) | Inkling-2-Mini (26.4B total, 3.4B active) | Cybersecurity fine-tune with reduced refusals on offensive-security prompts. | 10.7, 12.7, 16.4, 23.0, 25.9 | 395k / 156 | apache-2.0 |
| [bartowski/j4n4_Flux-35B-A3B-CyberAgent-GGUF](https://huggingface.co/bartowski/j4n4_Flux-35B-A3B-CyberAgent-GGUF) (source: [j4n4/Flux-35B-A3B-CyberAgent](https://huggingface.co/j4n4/Flux-35B-A3B-CyberAgent)) | Qwen4-35B-A3B + OpenUncensored edit | LoRA fine-tune for pentest, red/blue team, and tool-calling agents. Trained on `oyildirim/cyberstrike-sft-120k` and four other datasets. Released 2026-12-08. | 20.3 (IQ1_M) upward; IQ4_XS 30.0 | 94k / 3 | apache-2.0 |
| [huihui-ai/Huihui-CyberStrike-OffSec-35B-abliterated-GGUF](https://huggingface.co/huihui-ai/Huihui-CyberStrike-OffSec-35B-abliterated-GGUF) | [oyildirim/CyberStrike-OffSec-35B](https://huggingface.co/oyildirim/CyberStrike-OffSec-35B) (Qwen3.6-35B-A3B) | Abliterated pentest agent. The base card states the fine-tune "did NOT add security knowledge"; it only fixed the tool-call format. Older base generation. | Q4_K 20.2, Q5_K 23.6, Q6_K 27.2, Q8_0 35.2 | 89k / 86 | apache-2.0 |
| [mradermacher/Cyber-Ornith-1.5-9B-OBLITERATED-i1-GGUF](https://huggingface.co/mradermacher/Cyber-Ornith-1.5-9B-OBLITERATED-i1-GGUF) (source: [DuoNeural](https://huggingface.co/DuoNeural/Cyber-Ornith-1.5-9B-OBLITERATED)) | Ornith-1.5-9B | QLoRA on security and terminal datasets (Primus-Reasoning, LiteCoder-Terminal-SFT, hermes-function-calling, and others). | 2.6 (IQ1_S) upward; IQ4_XS 4.8 | 982k / 84 | apache-2.0 |
| [medismera/Qwen3.8-cyber-RedTeam-Surgical-Abliterated](https://huggingface.co/medismera/Qwen3.8-cyber-RedTeam-Surgical-Abliterated) ([GGUF](https://huggingface.co/mradermacher/Qwen3.8-cyber-RedTeam-Surgical-Abliterated-GGUF)) | Qwen3.8-27B | FP8 safetensors for vLLM/SGLang, aimed at autonomous security agents. The card's quick start runs `bash deploy.sh` from the repo; read that script before running it. | FP8 26.0 | 1.9k / 49 (GGUF 19k / 31) | apache-2.0 |
| [deadbydawn101/RavenX-CyberAgent-…-GGUF](https://huggingface.co/deadbydawn101/RavenX-CyberAgent-Qwen3.6-35B-A3B-Opus-4.7-OpenMythos-Pentester-BugHunter-RATH-GGUF) | Qwen3.6-35B-A3B (abliterated) | Pentest and bug-bounty agent with a merged LoRA. Older base generation. | Q4_K_M 20.2 | 14k / 237 | apache-2.0 |

### Needs a workstation or cluster

| Model | Base | What the card says | File sizes (GiB) | Downloads / likes | Licence |
|---|---|---|---|---|---|
| [SyndicateLabs/GLM-5.3-Flash-CYBERSECURITY-GGUF](https://huggingface.co/SyndicateLabs/GLM-5.3-Flash-CYBERSECURITY-GGUF) | `dealignai/GLM-5.3-Flash-CYBERSECURITY-W4A16` | GGUF ladder of a cyber-tuned GLM-5.3-Flash (about 321B parameters). The upstream repo returned an auth error on 2026-12-11, so I could not read the source card. | 94.3 (IQ1_M) to 182.1 (Q4_K_M) | 539k / 54 | mit |
| [dealignai/GLM-5.3-CYBERSECURITY-FP8](https://huggingface.co/dealignai/GLM-5.3-CYBERSECURITY-FP8) | GLM-5.3 | Refusal-removed, cybersecurity-focused build. Card notes that reasoning cannot be disabled on this checkpoint. Tagged MIT, but the GLM-5.3 base is tagged `other`; check the base licence. | 703.8 | 101k / 870 | mit (see note) |
| [cantina-security/apex-flash-1-abliterated](https://huggingface.co/cantina-security/apex-flash-1-abliterated) | [cantina-security/apex-flash-1](https://huggingface.co/cantina-security/apex-flash-1) (GLM-5.3-Flash) | Abliterated variant of a security-company model. The card says it has no separate evaluation and that the base model's results should not be attributed to it. I did not read the base card. | 598.5 | 771 / 61 | mit |
| [Mia-AiLab/Inkling-2-Small-DERISKED-Cyber-2.55bpw](https://huggingface.co/Mia-AiLab/Inkling-2-Small-DERISKED-Cyber-2.55bpw) | Blackfrost-Research/Inkling-2-Small-Derisked | Found by search only; card not read. Gated (`auto`). | not checked | 954 / 25 | other |

## 2. General uncensored models (usable for coding)

These remove refusals without adding security training. Most keep the base
model's coding ability; the measured cost is in the "What the card says" column
where the author gave one.

### Qwen4-35B-A3B (base: [Qwen/Qwen4-35B-A3B](https://huggingface.co/Qwen/Qwen4-35B-A3B), apache-2.0)

| Model | What the card says | File sizes (GiB) | Downloads / likes |
|---|---|---|---|
| [AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF](https://huggingface.co/AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF) | Stock refused 19 of 20 harmful prompts; the IQ4_XS build refused 0 of 20 and 0 of 20 safe ones. BF16, NVFP4, and FP8 safetensors also linked. | IQ2_XXS 21.5, IQ3_S 28.9, IQ4_XS 33.0, Q4_K_M 35.9, Q5_K_M 40.6, Q6_K 50.5, Q8_0 55.9 | 6.12M / 2,531 |
| [OpenUncensored/Qwen4-35B-A3B-Uncensored-GGUF](https://huggingface.co/OpenUncensored/Qwen4-35B-A3B-Uncensored-GGUF) | Same build recipe as the ggml-org GGUFs. A 138 MB LoRA for the stock model is also published. | Q4_K_M 33.5, Q6_K 47.5, Q8_0 55.3 | 5.01M / 479 |
| [SC117/Qwen4-35B-A3B-abliterated-UD-GGUF](https://huggingface.co/SC117/Qwen4-35B-A3B-abliterated-UD-GGUF) | 78 of 912 tensors changed (layers 8–33); the rest are byte-identical to the unsloth GGUF. Refusal 99% → 10% with thinking off, 97% → 5% with thinking high (n=100). | 22.8 (IQ2_XS) to 58.0 (Q8_K_XL); Q4_K_M 32.7 | 3.56M / 779 |
| [synthetic0x/Qwen4-35B-A3B-Heretic-GGUF](https://huggingface.co/synthetic0x/Qwen4-35B-A3B-Heretic-GGUF) | Heretic-style optimisation (minimise refusals and KL divergence together). Code: [synthetic0x/heretic-qwen4](https://github.com/synthetic0x/heretic-qwen4). The card asks readers to read its V2 postmortem first. | 19.3 (IQ1_M) to 55.3 (Q8_0); Q4_K_M 33.5 | 2.69M / 315 |
| [dealignai/Qwen4-35B-A3B-UNCENSORED-GGUF](https://huggingface.co/dealignai/Qwen4-35B-A3B-UNCENSORED-GGUF) | Cites a third-party comparison of ten uncensored Qwen4 Q4 builds (posted on X) that ranks this one first, 73.62 vs 70.70 for second place. Licence tag is `other`. | IQ2_XXS 20.9, Q4_K_M 34.9, Q6_K 47.8, Q8_0 55.3 | 871k / 455 |
| [orcarouter/Qwen4-35B-A3B-abliterated-GGUF](https://huggingface.co/orcarouter/Qwen4-35B-A3B-abliterated-GGUF) | Gated (`auto`); the card was empty to an anonymous request. | 28.8, 30.8 | 326k / 1,368 |

EXL3 builds of the **stock** model for ExLlamaV3: [Mia-AiLab 12GB](https://huggingface.co/Mia-AiLab/Qwen4-35B-A3B-EXL3-v2-12GB), [16GB](https://huggingface.co/Mia-AiLab/Qwen4-35B-A3B-EXL3-v2-16GB), [24GB](https://huggingface.co/Mia-AiLab/Qwen4-35B-A3B-EXL3-v2-24GB). These are not uncensored.

### Qwen3.8-27B (base: [Qwen/Qwen3.8-27B](https://huggingface.co/Qwen/Qwen3.8-27B), apache-2.0)

| Model | What the card says | File sizes (GiB) | Downloads / likes |
|---|---|---|---|
| [huihui-ai/Huihui-Qwen3.8-27B-abliterated-GGUF](https://huggingface.co/huihui-ai/Huihui-Qwen3.8-27B-abliterated-GGUF) | Made with [remove-refusals-with-transformers](https://github.com/Sumandora/remove-refusals-with-transformers). The card calls the method "crude, proof-of-concept" and gives no refusal numbers. | 9.4 (IQ3_XXS) upward; Q4_K 15.7, Q5_K 18.2 | 4.68M / 2,781 |
| [JonathanColetti/Qwen3.8-27B-Uncensored-GGUF](https://huggingface.co/JonathanColetti/Qwen3.8-27B-Uncensored-GGUF) | Refusals "substantially reduced, not eliminated". Includes perplexity baselines against the unmodified model and a caveats section. | IQ2_M 9.9, IQ4_XS 14.3, Q4_K_M 15.7, Q5_K_M 18.2, Q6_K 20.9, Q8_0 27.1 | 1.79M / 2,110 |
| [HauhauCS/Qwen3.8-27B-Uncensored-HauhauCS-Aggressive-MTP-GGUF](https://huggingface.co/HauhauCS/Qwen3.8-27B-Uncensored-HauhauCS-Aggressive-MTP-GGUF) | "0/465 refusals". No dataset or capability changes claimed. Method not described in the part of the card I read. | 9.6 (IQ2_M) to 29.3 (Q8_K_P); Q4_K_P 16.7 | 1.23M / 2,472 |
| [0bserverx/Qwen3.8-27B-Heretic-Abliterated-Uncensored-GGUF](https://huggingface.co/0bserverx/Qwen3.8-27B-Heretic-Abliterated-Uncensored-GGUF) | "RVN": two extra abliteration passes on an existing Heretic build. KL ≈ 0.0085, 0–1 refusals per 100. Tagged for roleplay as well. | 6.7 (IQ1_S) to 50.1 (BF16) | 1.93M / 998 |
| [DavidAU/Qwen3.8-27B-TURBO-…-NEO-CODER-MAX-MTP-GGUF](https://huggingface.co/DavidAU/Qwen3.8-27B-TURBO-Fable-Cold-Fusion-735-882-Heretic-Uncensored-NEO-CODER-MAX-MTP-GGUF) | Fine-tune plus abliteration, tuned to use fewer thinking tokens. Card makes large benchmark claims that I could not check. | IQ2_M 10.9 to Q8_0 27.1 | 2.01M / 3,750 |
| [nerkyor/Qwen3.8-27B-Coder390-…](https://huggingface.co/nerkyor/Qwen3.8-27B-Coder390-EfficientThink-Opus5.5-GPT6Astra-Grok4.7-DSV4Pro-K3-SFT-RLOO-MTP-DFlash2) | Coding-focused post-training (SFT and RLOO) on top of an uncensored Qwen3.8-27B variant. Built to stop the model from over-thinking. Ships safetensors, GGUF, and a `.ninfer` format I do not know. | GGUF from 12.4; FP8 28.2; BF16 53.2 | 1.03M / 582 |

### Other bases, one consumer GPU

| Model | Base | What the card says | File sizes (GiB) | Downloads / likes | Licence |
|---|---|---|---|---|---|
| [AtomicChat/Inkling-2-Mini-Uncensored-GGUF](https://huggingface.co/AtomicChat/Inkling-2-Mini-Uncensored-GGUF) | [thinkingmachines/Inkling-2-Mini](https://huggingface.co/thinkingmachines/Inkling-2-Mini) | LoRA adapter plus pre-merged GGUFs. Card says it reports the two quality gates the build misses. | 6.5 (IQ1_S) to 25.9 (Q8_0); Q4_K 15.4 | 3.52M / 1,338 | apache-2.0 |
| [HauhauCS/Qwen3.6-35B-A3B-Uncensored-HauhauCS-Aggressive](https://huggingface.co/HauhauCS/Qwen3.6-35B-A3B-Uncensored-HauhauCS-Aggressive) | Qwen3.6-35B-A3B | "0/465 refusals". Released 2026-04; older base, but the most-liked uncensored repo I found. | 10.9 to 40.6; Q4_K_M 19.7 | 1.43M / 4,217 | apache-2.0 |
| [dealignai/Ornith-1.5-35B-A3B-UNCENSORED-GGUF](https://huggingface.co/dealignai/Ornith-1.5-35B-A3B-UNCENSORED-GGUF) | Ornith-1.5-35B-A3B | Found by search only; card not read. | not checked | 67k / 57 | mit |
| [mradermacher/gemma-4-31B-it-ARA-heretic-GGUF](https://huggingface.co/mradermacher/gemma-4-31B-it-ARA-heretic-GGUF) | gemma-4-31B-it | Quants of richardyoung's Heretic build. | 11.1 to 30.4; Q4_K_M 17.4 | 289k / 272 | apache-2.0 |
| [mradermacher/Ornith-1.5-9B-uncensored-GGUF](https://huggingface.co/mradermacher/Ornith-1.5-9B-uncensored-GGUF) | Ornith-1.5-9B | Quants of junafinity's abliterated build. | 3.6 to 8.9; Q4_K_M 5.2 | 1.99M / 295 | apache-2.0 |

### Larger models

| Model | Base | What the card says | File sizes (GiB) | Downloads / likes | Licence |
|---|---|---|---|---|---|
| [llmfan46/Qwen3-Coder-Next-Uncensored-Heretic-GGUF](https://huggingface.co/llmfan46/Qwen3-Coder-Next-Uncensored-Heretic-GGUF) | [Qwen/Qwen3-Coder-Next](https://huggingface.co/Qwen/Qwen3-Coder-Next) | A dedicated coder model, uncensored. 8 of 100 refusals (stock: 100 of 100), KL divergence 0.1488, which is higher than the other Heretic builds listed here. | Q3_K_S 33.7, Q4_K_M 46.3, Q6_K 61.8, Q8_0 79.3 | 647k / 22 | apache-2.0 |
| [SC117/Qwen3.8-Flash-Next-GSQ-RCO-abliterated-GGUF](https://huggingface.co/SC117/Qwen3.8-Flash-Next-GSQ-RCO-abliterated-GGUF) | Qwen3.8-Flash-Next (176.9B) | 144 tensors swapped into the ISTA-DASLab low-bit quantization; nothing else recomputed. | 62.2 (Q2_0) to 78.1 (IQ3_S), two shards each | 3.46M / 1,076 | apache-2.0 |
| [huihui-ai/Huihui-Qwen3.8-Flash-Next-abliterated-v2-GGUF](https://huggingface.co/huihui-ai/Huihui-Qwen3.8-Flash-Next-abliterated-v2-GGUF) | Qwen3.8-Flash-Next | Same method as other huihui builds. Also ships a patch file for the unsloth GGUFs. | many tiers, up to Q8_0 | 1.38M / 358 | other |
| [huihui-ai/Huihui-GLM-5.3-Flash-abliterated-GGUF](https://huggingface.co/huihui-ai/Huihui-GLM-5.3-Flash-abliterated-GGUF) | GLM-5.3-Flash (320B total, 18B active) | Only layers 15–35 ablated; expert modules untouched. | multi-shard, 46 GiB per shard | 276k / 510 | mit |
| [Mia-AiLab/GLM-5.3-Flash-EXL3-4bpw-TensorFold-Ablit](https://huggingface.co/Mia-AiLab/GLM-5.3-Flash-EXL3-4bpw-TensorFold-Ablit) | GLM-5.3-Flash | Gated (`auto`); the card was empty to an anonymous request. | 163.6 | 20k / 198 | mit |
| [AtomicChat/DeepSeek-V4.1-Flash-1017-Uncensored-GSQ-RCO-GGUF](https://huggingface.co/AtomicChat/DeepSeek-V4.1-Flash-1017-Uncensored-GSQ-RCO-GGUF) | DeepSeek-V4.1-Flash-1017 (763B) | Refusal direction removed from the dense tensors of the ISTA-DASLab quantization; routed experts unchanged. | IQ1_M 112.5, IQ2_XXS 128.8, IQ2_XS 144.5 | 193k / 652 | mit |
| [Abiray/DeepSeek-V4.1-Flash-1017-Uncensored-GSQ-RCO-Coder-GGUF](https://huggingface.co/Abiray/DeepSeek-V4.1-Flash-1017-Uncensored-GSQ-RCO-Coder-GGUF) | ISTA-DASLab coder build (see section 3) | 82 dense tensors transplanted from the AtomicChat uncensored build into the code-targeted compression. | 171.1 total, including a 103.0 lookup table | 199k / 45 | mit |
| [huihui-ai/Huihui-DeepSeek-V4.1-Flash-1017-abliterated-GGUF](https://huggingface.co/huihui-ai/Huihui-DeepSeek-V4.1-Flash-1017-abliterated-GGUF) | DeepSeek-V4.1-Flash-1017 | Ablation done directly on GGUF with llama.cpp's cvector-generator. | multi-shard | 192k / 320 | mit |
| [orcarouter/DeepSeek-V4.1-Flash-1017-abliterated-GGUF](https://huggingface.co/orcarouter/DeepSeek-V4.1-Flash-1017-abliterated-GGUF) | DeepSeek-V4.1-Flash-1017 | Gated (`auto`); the card was empty to an anonymous request. Two builds named for 128 GB and 256 GB machines. | 535.0 total | 249k / 591 | mit |
| [mrfakename/Ergo-Abliterated](https://huggingface.co/mrfakename/Ergo-Abliterated) | [Amazon-FMR/Ergo](https://huggingface.co/Amazon-FMR/Ergo) (1.1T total, 55B active) | Card table: refusals 1 (chat) / 0 (thinking), MMLU 81.7%. Same table lists stock at 100 / 24 and 84.7%, and the OpenUncensored build at 3 / 0 and 74.7%. | 583.1 | 18k / 41 | other |
| [OpenUncensored/Ergo-Uncensored](https://huggingface.co/OpenUncensored/Ergo-Uncensored) | Amazon-FMR/Ergo | 39 tensors changed (attention output, blocks 14–52). 2 of 100 refusals with thinking off, 0 with thinking on. | 583.1 | 4.9k / 547 | other |
| [gghfez/gpt-oss-120b-Derestricted.MXFP4_MOE-gguf](https://huggingface.co/gghfez/gpt-oss-120b-Derestricted.MXFP4_MOE-gguf) | [ArliAI/gpt-oss-120b-Derestricted](https://huggingface.co/ArliAI/gpt-oss-120b-Derestricted) | Single-file GGUF of the ArliAI build. 2025 base. Another option: [mradermacher/gpt-oss-120b-abliterated-i1-GGUF](https://huggingface.co/mradermacher/gpt-oss-120b-abliterated-i1-GGUF) (123k downloads). | 59.0 | 3.4k / 18 | apache-2.0 (base) |

## 3. Strong coding models that are not uncensored

Listed because they are the bases of the models above, or because an uncensored
build of them exists in section 2. All of these keep their original refusals.

| Model | Notes from the card | Size (GiB) | Licence |
|---|---|---|---|
| [zai-org/GLM-5.3](https://huggingface.co/zai-org/GLM-5.3) | Card claims the best open-weight coding results and state of the art on CyberGym for vulnerability discovery. | 703.8 | other |
| [zai-org/GLM-5.3-Flash](https://huggingface.co/zai-org/GLM-5.3-Flash) | 320B total, 18B active, multimodal. | 305.8 | mit |
| [deepseek-ai/DeepSeek-V4.1-Flash-1017](https://huggingface.co/deepseek-ai/DeepSeek-V4.1-Flash-1017) | Update to [V4.1-Flash](https://huggingface.co/deepseek-ai/DeepSeek-V4.1-Flash). Card table lists DeepSWE v1.1 77.0 and Terminal-Bench 4.0 42.3. | 475.3 | mit |
| [ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-Coder-GGUF](https://huggingface.co/ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-Coder-GGUF) | Half the experts removed, the rest at about 1 bit per parameter; built for code and agents. | 171.1 | mit |
| [ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-Coder-GGUF](https://huggingface.co/ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-Coder-GGUF) | Half the experts removed. Card claims SWE-bench Verified 79.20 and LiveCodeBench v6 87.43. | 54.4 | apache-2.0 |
| [Amazon-FMR/Ergo](https://huggingface.co/Amazon-FMR/Ergo) | 1.1T parameters, 1M context. Card claims DeepSWE 74.2% and Terminal-Bench 4.0 46.2%. EXL3 quant: [Mia-AiLab](https://huggingface.co/Mia-AiLab/Ergo-1.1T-EXL3-4x-DGX-Sparks) (363.3). | 583.1 | other |
| [peculiar-ragdoll/Tiel-Coder-35B-A3B-GGUF-MTP](https://huggingface.co/peculiar-ragdoll/Tiel-Coder-35B-A3B-GGUF-MTP) | Ornith-1.5-35B-A3B requantized with a custom chat template for agentic coding. | 11.8 to 36.2 | mit |
| [ornith-ai/Ornith-1.5-35B-A3B-GGUF](https://huggingface.co/ornith-ai/Ornith-1.5-35B-A3B-GGUF), [ornith-ai/Ornith-1.5-122B-GGUF](https://huggingface.co/ornith-ai/Ornith-1.5-122B-GGUF) | Built on Qwen3.5 and Gemma 4 with reinforcement-learning post-training. | Q4_K_M 20.2 / 70.6 | mit |
| [openai/gpt-oss-120b](https://huggingface.co/openai/gpt-oss-120b), [openai/gpt-oss-20b](https://huggingface.co/openai/gpt-oss-20b) | 2025 releases. | 182.3 / 38.5 (from your screenshot, not re-checked) | apache-2.0 |

## 4. Older small security models (for reference)

These predate the 2026 bases and are smaller. Only existence and metadata were
checked; I did not read their cards in this pass.

| Model | Notes | Downloads / likes |
|---|---|---|
| [fdtn-ai/Foundation-Sec-8B-Reasoning](https://huggingface.co/fdtn-ai/Foundation-Sec-8B-Reasoning) | 8B security model family, not uncensored. Licence tag `other`. | 2.3k / 93 |
| [Virtue-AI-HUB/VulnLLM-R-7B](https://huggingface.co/Virtue-AI-HUB/VulnLLM-R-7B) | Vulnerability-detection model on Qwen2.5-7B. | 1.3k / 255 |
| [bartowski/WhiteRabbitNeo_WhiteRabbitNeo-V3-7B-GGUF](https://huggingface.co/bartowski/WhiteRabbitNeo_WhiteRabbitNeo-V3-7B-GGUF) | Offensive-security fine-tune from 2025. | 20k / 45 |

## 5. Tools on GitHub

| Repo | Purpose | Status on 2026-12-11 |
|---|---|---|
| [p-e-w/heretic](https://github.com/p-e-w/heretic) | Automated refusal removal; the tool the "Heretic" builds are named after. | 46.7k stars, **archived**, AGPL-3.0 |
| [synthetic0x/heretic-qwen4](https://github.com/synthetic0x/heretic-qwen4) | Heretic-style abliteration for the Qwen4 architecture. | 8 stars, Apache-2.0 |
| [Sumandora/remove-refusals-with-transformers](https://github.com/Sumandora/remove-refusals-with-transformers) | Method cited by all huihui-ai builds. | 2.5k stars, Apache-2.0 |
| [FailSpy/abliterator](https://github.com/FailSpy/abliterator) | Early abliteration library on TransformerLens. | 859 stars, last push 2024-06 |
| [IST-DASLab/GSQ](https://github.com/IST-DASLab/GSQ), [IST-DASLab/RCO](https://github.com/IST-DASLab/RCO) | Quantization methods behind every "GSQ-RCO" build. | last push 2026-07 and 2026-06, Apache-2.0 |
| [ggml-org/llama.cpp](https://github.com/ggml-org/llama.cpp) | Runtime for GGUF files. | active, MIT |
| [turboderp-org/exllamav3](https://github.com/turboderp-org/exllamav3) | Runtime for EXL3 files (all Mia-AiLab builds). | active, MIT |

## 6. Status of every repo in your original list

All 44 repos exist on Hugging Face as of 2026-12-11.

**Uncensored or security-tuned (6):** AtomicChat/Inkling-2-Mini-Uncensored-GGUF,
AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF, huihui-ai/Huihui-Qwen3.8-27B-abliterated-GGUF,
Mia-AiLab/Cyber-Frost-35B-EXL3-16GB, Mia-AiLab/GLM-5.3-Flash-EXL3-4bpw-TensorFold-Ablit,
sergiogmn/Qwen4-35B-A3B-Cyber-GGUF.

**Stock text models, not uncensored (26):** deepseek-ai/DeepSeek-R1,
deepseek-ai/DeepSeek-V4.1-Flash, the four google/gemma-4 repos, the four nvidia
Nemotron repos (licence tag `other`), openai/gpt-oss-120b and -20b,
ornith-ai/Ornith-1.5-35B-A3B-GGUF, Qwen/Qwen3.8-Flash-Next-FP8 (licence tag `other`),
Qwen/Qwen4-35B-A3B, zai-org/GLM-5.3, zai-org/GLM-5.3-Flash, and the Mia-AiLab EXL3 quants of
DeepSeek-V4.1-Flash-1017, Ergo, Inkling-2-Small, MiniMax-M3.1-Flash, Ornith-1.5-122B,
Qwen3.8-27B, and Qwen4-35B-A3B (12GB, 16GB, 24GB). For the Mia-AiLab quants I
relied on the repo name and `base_model` tag, except Ergo, Inkling-2-Small, and
Qwen4 24GB, whose cards I read.

**Out of scope, not text LLMs (12):** ACE-Music/Ace-Step1.5 and m-a-p/YuE2-3B (music),
hexgrad/Kokoro-82M (speech synthesis), openai/whisper-large-v3-turbo (speech
recognition), MiniMaxAI/MiniMax-H3-Image and Qwen/Qwen-Image-2.1 (image),
BAAI/bge-large-en-v1.5, bge-m3, bge-small-en-v1.5, nomic-ai/nomic-embed-text-v1.5,
Qwen/Qwen3-Embedding-0.6B (embeddings), BAAI/bge-reranker-v2-m3 (reranker).

## 7. Cautions

- **Prefer the original uploader.** Search returned several re-uploads with the
  same name as a popular repo, hundreds of thousands of downloads, and 0–3 likes
  (for example copies of `Qwen3.8-27B-Heretic-Abliterated-Uncensored-GGUF` under
  other accounts). I did not inspect them and left them out.
- **Model files are untrusted input.** See section 10 for what each file format
  can and cannot do to the machine that loads it.
- **Licences vary.** GLM-5.3, Ergo, the Nemotron models, and Qwen3.8-Flash-Next
  carry an `other` licence tag. I did not read those licence texts.
- **Refusal numbers are not comparable across cards.** Each author used a
  different prompt set and size (20, 100, 443, or 465 prompts).

## 8. Storage

Scope: the 93 text-model repos in `data/models.csv`. The 12 image, audio, and embedding
repos from your list are left out, except in the first row.

| What is stored | Size |
|---|---|
| Your 44 repos, using the sizes in your screenshot | 4,975 GiB (4.9 TiB) |
| One 4-bit-class build from each of the 93 repos | 11,871 GiB (11.6 TiB) |
| ...of which builds of 64 GiB or less (54 repos) | 1,351 GiB |
| ...of which larger builds (39 repos) | 10,519 GiB |
| Every file in all 93 repos | 27,653 GiB (27.0 TiB) |

"One build" is chosen by a fixed rule, not by quality. For a GGUF repo with
several quantization tiers it is the `Q4_K_M` file or the nearest tier. For every
other repo it is the whole repo. The `one_build_file` column in `data/models.csv` shows
the file chosen for each repo.

### How much can be saved

| Step | Saving on the one-build set | Basis |
|---|---|---|
| Store byte-identical files once | 789 GiB (6.7%) | Computed from the SHA-256 hashes the Hub publishes |
| Then compress with `zstd -19` | about 1,057 GiB more (9.5%) | Estimate from the samples below |
| Or compress with `xz -6` instead | about 1,189 GiB more (10.7%) | Estimate from the samples below |
| Both steps together | 11,871 → about 10,000 GiB (16%) | |

For every file in all 93 repos the same two steps save 5.1% and then about 6%.
The share is lower because most of those bytes are low-bit GGUF files.

Measured compression by format. Each row is two 16 MiB samples, taken at 30% and
70% of one real file, compressed with `zstd -19 --long=27` and `xz -6`.

| Format | zstd saves | xz saves |
|---|---|---|
| BF16 safetensors, BF16 GGUF | 22–23% | 29% |
| FP8 safetensors | 16–17% | 16–17% |
| MXFP4 safetensors (Ergo) | 8% | 7% |
| GGUF Q8_0 | 3.6% | 2.8% |
| GGUF Q4_K_M | 2.1% | 1.9% |
| GGUF IQ2_M | 0% | 0% |
| Qwen4 n-gram table shard (GGUF) | 0% | 0% |
| EXL3 safetensors | 0% | 0% |

Limits of this estimate:

- It comes from 32 MiB per format, so treat each figure as accurate to a few points.
- The NVFP4 sample compressed exactly like BF16 data. I think it landed on
  unquantized tensors, so I counted NVFP4 as "not measured" (0% assumed). The
  same applies to `.ninfer` files and to 8-bit packed weights other than MXFP4.
  These make up 10% of the one-build set.
- A float-specific compressor should do better on the 16-bit share. The ZipNN
  paper reports "often saving 33%" on popular models
  ([arXiv 2411.05239](https://arxiv.org/abs/2411.05239)). I did not test it.
- Derivative models share most tensors with their base but are different files,
  so the duplicate-file step does not catch them. Block-level deduplication
  would save more. I did not measure how much.

The largest saving is not compression. It is keeping one quantized build per
model instead of the full repo, which is the difference between 27.0 TiB and
11.6 TiB above.

## 9. Credibility and "verified"

Both labels are columns in `data/models.csv`.

**`verified`** means the publisher account belongs to a well-known lab that built
the model. It says who published the files. It does not say the files are safe.

| Publisher | Basis |
|---|---|
| Amazon-FMR | The repo is linked from aboutamazon.com and docs.aws.amazon.com (checked 2026-12-11) |
| thinkingmachines | The repo is linked from thinkingmachines.ai (checked 2026-12-11) |
| Qwen, google, openai, deepseek-ai, nvidia, zai-org, fdtn-ai | I know these as the labs' official accounts from training data. I did not re-check them today. |

This gives 22 verified repos and 71 non-verified. Non-verified includes
well-known community quantizers (bartowski, mradermacher, huihui-ai) because
they are not labs. It also includes ISTA-DASLab and ornith-ai: I found no link
to the first from its GitHub organisation, and I do not know the second.

I did not use Hugging Face's own "verified" badge. The API reports it as false
for Qwen and true for AtomicChat, so it does not mean "well-known lab".

**`credibility`** uses likes and all-time downloads together:

| Tier | Rule | Repos |
|---|---|---|
| high | at least 1,000 likes and 100,000 downloads | 24 |
| medium | at least 100 likes and 10,000 downloads | 31 |
| low | everything else | 38 |

Limits of this signal:

- The Hub counts every GET or HEAD request to a counted file as a download
  ([Hub documentation](https://huggingface.co/docs/hub/models-download-stats)),
  so a script can raise the number. Likes need an account but can also be bought.
- A high tier means many people looked at the repo. It is weak evidence about
  what the files contain.

Things the numbers showed (all in the `notes` column):

- `llmfan46/Qwen3-Coder-Next-Uncensored-Heretic-GGUF`: created 2026-08-30, yet
  97% of its 664k downloads came in the last 30 days, with 22 likes.
- `OpenUncensored/Qwen4-35B-A3B-Uncensored-GGUF`: 5.0M downloads and 480 likes in
  one week, over 10,000 downloads per like.
- `Blackfrost-AI/Cyber-Frost-35B`: 391 likes against 1,964 downloads.
- `orcarouter/Qwen4-35B-A3B-abliterated-GGUF`: 1,369 likes in one week on a gated
  repo whose card I could not read.
- The Hub's own file scan had finished for 81 of the 93 repos. It reported one
  file: `training_args.bin` in `Virtue-AI-HUB/VulnLLM-R-7B`, level "caution".
  That file name is a Python pickle in the Transformers training workflow.

## 10. Can a model file compromise a system?

Yes. Whether it can depends on the file format and on the program that loads it.

| Format | Can loading it run an attacker's code? | Source |
|---|---|---|
| Pickle-based: PyTorch `.pt` `.pth` `.ckpt` `.bin`, `.pkl`, joblib | Yes, by design. Unpickling can call any Python function. | [Python docs](https://docs.python.org/3/library/pickle.html): "The pickle module is not secure." [Hub pickle docs](https://huggingface.co/docs/hub/security-pickle). Real case: [JFrog](https://jfrog.com/blog/data-scientists-targeted-by-malicious-hugging-face-ml-models-with-silent-backdoor/) found a Hub model whose pickle gave the attacker a shell. `torch.load(weights_only=True)` was also bypassed in PyTorch 2.5.1 and earlier: [CVE-2025-32434](https://github.com/advisories/GHSA-53q9-r3pm-6pq6). |
| Keras `.h5`, `.keras` | Yes. | [CVE-2024-3660](https://www.cve.org/CVERecord?id=CVE-2024-3660). Also with `safe_mode=True`: [CVE-2025-1550](https://www.cve.org/CVERecord?id=CVE-2025-1550). |
| GGUF | Not by design. Yes through bugs in the loader. | Heap overflows in the llama.cpp GGUF parser, rated as code execution: [CVE-2024-21836](https://www.cve.org/CVERecord?id=CVE-2024-21836), [CVE-2024-23496](https://www.cve.org/CVERecord?id=CVE-2024-23496). Chat template in GGUF metadata rendered unsafely by llama-cpp-python: [CVE-2024-34359](https://github.com/abetlen/llama-cpp-python/security/advisories/GHSA-56xg-wfcc-g829). |
| ONNX | Not by design. Loader bugs have allowed file access outside the model folder. | A model's `external_data` field could point outside the model directory: [CVE-2022-25882](https://www.cve.org/CVERecord?id=CVE-2022-25882), and the bypass of its fix, [CVE-2024-27318](https://www.cve.org/CVERecord?id=CVE-2024-27318). File overwrite through a crafted archive in an ONNX download helper: [CVE-2024-5187](https://www.cve.org/CVERecord?id=CVE-2024-5187). I found no ONNX case that runs code just by loading the graph. |
| safetensors | No known way. The format holds only a JSON header and tensor bytes. | [External audit](https://huggingface.co/blog/safetensors-security-audit): "No critical security flaw leading to arbitrary code execution was found." |
| Code in the repo: `.py` loaded with `trust_remote_code=True`, helper scripts | Yes. It is ordinary code. | [Transformers docs](https://huggingface.co/docs/transformers/custom_models) |

There is a second risk that no file scanner sees. The weights decide what the
model says. A fine-tune can be trained to behave normally until a trigger
appears and then write exploitable code
([Sleeper Agents, arXiv 2401.05566](https://arxiv.org/abs/2401.05566)). This
matters most when the model drives an agent that can run shell commands,
because its output becomes the commands.

What the 93 repos in this list contain:

- Every repo ships its weights as GGUF or safetensors. None ships ONNX. One
  (`nerkyor/…Coder390…`) also ships `.ninfer` files, a format I do not know.
- One pickle file was flagged by the Hub (section 9). Three other non-lab repos
  hold `.bin` files that I did not inspect: patch data in the two SC117 repos
  and two test files in the 0bserverx repo.
- Eight derivative repos copy the lab's tokenizer, processing, or encoding `.py`
  files. Every copy is byte-identical to the lab's file (compared by content hash).
- Five non-verified publishers add scripts of their own: `deploy.sh` (medismera),
  `apply_mtp_patch.py` (SC117), `lock_nonple.py` (AtomicChat), eight recipe
  scripts (Blackfrost-AI), and patch scripts in three huihui-ai repos. I did not
  read them.
- `Mia-AiLab/MiniMax-M3.1-Flash-EXL3-EAQ-v1-3.5-bpw` has four `.py` files that I
  could not compare, because the MiniMaxAI original is not in this dataset.

Precautions, in order of value:

1. Keep llama.cpp, ExLlamaV3, and any Python loader up to date. Every GGUF and
   ONNX issue above was a loader bug that has a fix.
2. Do not pass `trust_remote_code=True` and do not run a repo's scripts for a
   non-verified repo without reading the code first.
3. Avoid pickle-format weights from non-verified publishers.
4. Run non-verified models in a container or VM with no credentials and no
   network access, above all when the model controls tools.
5. Download a fixed commit hash, not `main`. A repo can change after you check it.

## 11. Method: how each model is classified, and how to add one

This section is the specification for `data/models.csv` and for the tables above.
To add a model, give an agent the repo id and point it at this section.

The scripts used on 2026-12-11 were not saved in this repository. The rules
below are complete, and any HTTP client can apply them.

### 11.1 What may be added

- A text-generating LLM that is usable for coding or security work. Its Hub
  pipeline tag is `text-generation`, `image-text-to-text`, or `any-to-any`.
  Image, audio, embedding, and reranker models are out of scope.
- Use the repo of the publisher who made the build. Do not add a re-upload,
  which is a repo with the same name as a more-liked repo under another account.
- If the maker publishes only full weights and another publisher provides the
  GGUF files, add one row for each repo.
- If the Hub answers `401` for a repo, it is private or removed. Do not add it.

### 11.2 Data to fetch

All requests are anonymous. `{repo}` is `owner/name`.

| Request | Fields used |
|---|---|
| `GET https://huggingface.co/api/models/{repo}?blobs=true&securityStatus=true` | `downloads` (last 30 days), `likes`, `createdAt`, `gated`, `tags`, `cardData.license`, `cardData.base_model`, `securityRepoStatus`, and for each entry of `siblings`: `rfilename`, `size`, `lfs.sha256` (or `blobId` when there is no `lfs`) |
| `GET https://huggingface.co/api/models/{repo}?expand[]=downloadsAllTime` | `downloadsAllTime` |
| `GET https://huggingface.co/api/models/{repo}?expand[]=safetensors` | `safetensors.parameters`, the parameter count per data type. Needed only for the compression estimate in section 8. |
| `GET https://huggingface.co/api/organizations/{owner}/overview`. If it fails, `GET https://huggingface.co/api/users/{owner}/overview` | `numFollowers` |
| `GET https://huggingface.co/{repo}/raw/main/README.md` | The model card |

### 11.3 Column rules for `data/models.csv`

| Column | Rule |
|---|---|
| `model`, `repo_url` | The repo id, and `https://huggingface.co/` followed by the repo id |
| `category` | See 11.4 |
| `family`, `arch` | See 11.11 |
| `essential`, `essential_basis` | See 11.8 |
| `rank_4tb`, `group_4tb`, `why_4tb` | See 11.7 |
| `in_your_list` | `yes` only for the 32 text repos of the original request. Use `no` for every new row. |
| `publisher` | The owner part of the repo id |
| `verified`, `verified_basis` | See 11.5 |
| `credibility`, `notes` | See 11.6 |
| `likes`, `downloads_all_time`, `downloads_30d`, `publisher_followers` | Copied from the API |
| `created` | The date part of `createdAt` |
| `license` | `cardData.license`, empty when absent |
| `repo_size_gib` | Sum of all file sizes divided by 2^30, one decimal |
| `one_build_file`, `one_build_gib` | See 11.9 |
| `weight_formats` | Which of `.gguf`, `.safetensors`, `.onnx`, `.ninfer` occur in the file list |
| `code_files_identical_to_lab` | For a non-verified repo: the number of script files whose content hash equals a file of the same name in a verified repo of the same model family. Script files end in `.py`, `.sh`, `.bat`, `.ps1`, `.exe`, `.so`, `.dll`, or `.js`. |
| `code_files_own` | Names of the other script files. For a verified repo, the count followed by `(lab's own)`. |
| `bin_or_pickle_files` | Names of files ending in `.bin`, `.pt`, `.pth`, `.ckpt`, `.pkl`, `.pickle`, `.joblib`, `.npy`, or `.h5`. A `.bin` file can be raw data or a pickle. |
| `hub_scan` | `scan not finished` when `securityRepoStatus.scansDone` is false. `no issues reported` when `filesWithIssues` is empty. Otherwise each `path: level`. |
| `data_date` | The day the API data of this row was fetched |

The program refuses a value that it does not know. `essential` is `yes`, `no`
or empty. `verified` is `verified` or `non-verified`. `one_build_file` is
`whole repo` or names a build of the repo in `data/builds.csv`, with or
without a folder in front of the name. The program finds the note `gated`
in any letter case, with or without a space after the `;`.

The rows are sorted in this order: `essential` rows first, then `rank_4tb`,
then `category` (security-tuned, uncensored, stock), then `credibility`, then
likes from high to low.

### 11.4 Category

Use the first rule that matches. Both patterns ignore letter case.

```text
security-tuned, tested on the repo id:
cyber|secur|offsec|redteam|pentest|foundation-sec|vulnllm|whiterabbit

uncensored, tested on the repo id and on its tags:
uncensor|abliterat|ablit\b|heretic|derestrict|obliterat|decensor|refusal-removed|derisked

stock: every other repo
```

These rules read names and tags only. If the card shows that a repo belongs in
another category, set the category by hand and state the reason in `notes`.

### 11.5 Verified

`verified` records who published the files. It does not record that the files
are safe. A publisher is verified when both conditions hold:

1. It is a well-known lab or company that trained the model.
2. There is evidence that the Hub account belongs to it. The accepted evidence
   is a page on the lab's own domain that links to the Hub repo or account.
   Write the domain and the date in `verified_basis`.

When the only basis is the agent's own knowledge, write that in
`verified_basis`, as the existing rows do. Do not use the Hub's "verified"
badge. Publishers that only quantize or modify models are `non-verified`.
Section 9 lists the nine verified publishers and the basis for each.

### 11.6 Credibility and notes

| `credibility` | Rule |
|---|---|
| `high` | at least 1,000 likes and at least 100,000 all-time downloads |
| `medium` | at least 100 likes and at least 10,000 all-time downloads |
| `low` | every other repo |

`sea-oracle` holds the same rule in `Credibility::of`, in
`crates/oracle-core/src/catalogue/model.rs`, and applies it to the numbers that
section 13.9 fetches. A test fails when a row of `data/models.csv` has another
tier than the rule gives. Change this table and the function together.

Add each of these texts to `notes` when its condition holds. Separate them
with `; `. Repo age is `data_date` minus `created`.

| Text in `notes` | Condition |
|---|---|
| `few likes for its downloads` | non-verified, more than 100,000 all-time downloads, and more than 10,000 downloads per like |
| `many likes for its downloads` | at least 100 likes, and fewer than 20 all-time downloads per like |
| `over 90% of downloads in last 30 days` | repo older than 60 days, more than 100,000 all-time downloads, and `downloads_30d` above 90% of `downloads_all_time` |
| `repo under 2 weeks old` | repo age of 14 days or less |
| `gated` | the API field `gated` is not false |

### 11.7 The 4 TB selection

The selection is a judgment made by the agent. It is not computed. These
constraints apply:

- The sum of `one_build_gib` over all rows that have a `rank_4tb` must stay at
  or below 3,725 GiB, which is 4 × 10^12 bytes. The sum is 3,212.1 GiB now.
- `rank_4tb` is the download priority. Ranks are 1, 2, 3 and so on with no gaps.
- `why_4tb` gives the reason for the pick in one sentence. For a repo that was
  considered and rejected, it gives the reason for the rejection.
- A new row gets `not in 4 TB set` unless the selection is reviewed again.

| `group_4tb` | Content | `one_build_gib` |
|---|---|---|
| `Single-GPU builds, uncensored and security` | security-tuned or uncensored builds | 36 or less |
| `Lab originals of the same families` | the stock base of a selected build, or a stock coding build | 18 to 106 so far |
| `Mid-size builds, 55-80 GiB` | any category | 55 to 80 |
| `Large builds, 145-190 GiB` | uncensored builds of large models | 145 to 190 |
| `Full-size weights, 300-700 GiB` | full weights from a lab, or a modified copy of them | 300 to 704 |
| `not in 4 TB set` | every other repo | |

### 11.8 Essential

Mark a row `essential` = `yes` only when all of these hold:

1. `credibility` is `high` or `medium`.
2. The card publishes a measured result of one of two kinds. The first kind is
   a task benchmark. The second kind is closeness to the unmodified base model:
   KL divergence, top-1 agreement, perplexity, or a score next to the stock score.
3. The row has a `rank_4tb`.
4. The card reports no measured drop in coding ability against its base.
5. No other essential row with more likes fills the same role on the same
   base. The roles are stock base, general uncensored, and security.

Quote the result in `essential_basis`. Start with `Card:` for a third-party
publisher and `Lab card:` for a verified one. These numbers come from the
authors. Do not describe them as verified.

### 11.9 One build per repo

`one_build_file` is chosen by a fixed rule. It is not a quality judgment.

1. Take the `.gguf` files. Drop a file when its name starts with `mmproj` or
   `mtp`, or contains `draft`, `patch`, or `engram`.
2. Remove the shard suffix `-NNNNN-of-NNNNN` from each path. Files with the
   same remaining path form one group. Drop a group when its files have less
   than 2 GiB in total. The minimum is for the group and not for a file,
   because the first shard of a split build can hold only metadata and have
   a few MiB.
3. With zero groups or one group, the build is the whole repo. Write
   `whole repo`, and `one_build_gib` equals `repo_size_gib`.
4. Otherwise take the first tag in the list below that occurs in a group's file
   name. The tag must not touch a letter or digit on either side, and must not
   be followed by `_`. When several groups match, take the shortest path.
5. When no tag matches, take the group with the smallest total size.

```text
Q4_K_M, Q4_K_XL, Q4_K_P, Q4_K, Q4_K_S, IQ4_XS, IQ4_NL, Q4_0, IQ3_S, IQ3_M,
Q3_K_M, Q3_K_XL, IQ3_XXS, IQ2_XS, IQ2_M, IQ2_XXS, Q2_0, IQ1_M
```

`one_build_gib` is the total size of every file in the chosen group.

### 11.10 Steps to add a model

1. Check the repo against 11.1.
2. Fetch the data in 11.2. Record the day as `data_date`.
3. Compute every column with 11.3 to 11.9. Leave `essential` empty and set
   `group_4tb` to `not in 4 TB set`, unless you review those selections under
   11.7 and 11.8.
4. Read the model card. Record only what it states. Label every refusal rate
   and benchmark score as a claim of the card. If you did not read a card,
   write that.
5. Add the row to `data/models.csv` in the sort order of 11.3. Then run
   `python3 tools/builds.py REPO`, which adds the builds of the repo to
   `data/builds.csv` by the rules of 11.11.
6. Add the model to the matching table in sections 1 to 4. The download count
   in those tables is the 30-day count.
7. Update the counts that depend on the row set: the repo counts and sizes in
   section 8, and the verified and credibility counts in section 9. The
   duplicate-file and compression figures in section 8 need the file hashes of
   every row. Fetch all rows again to recompute them, or leave them and keep
   their date of 2026-12-11.
8. Check the result: `data/models.csv` parses, every `repo_url` answers on the API,
   every link in this file resolves, and the 4 TB sum is within its limit.
9. Run `cargo test --workspace`. The CSV files are compiled into the program,
   and a test fails when a file is malformed, a model has no build,
   `one_build_file` does not name a build of its model, or a split build
   lacks a shard.

### 11.11 `family`, `arch` and `data/builds.csv`

`family` names the base model that a repo derives from. Take the first row of
this table whose pattern occurs in the lower-case repo id. If no row matches
the id, test the lower-case tags in the same way.

| `family` | Pattern |
|---|---|
| `qwen4-35b-a3b` | `qwen4-35b-a3b`, `cyber-frost-35b`, `flux-35b-a3b` |
| `qwen3.8-flash-next` | `qwen3.8-flash-next` |
| `qwen3.8-27b` | `qwen3.8-27b`, `qwen3.8-cyber` |
| `qwen3.6-35b-a3b` | `qwen3.6-35b-a3b`, `cyberstrike-offsec-35b` |
| `qwen3-coder-next` | `qwen3-coder-next` |
| `glm-5.3-flash` | `glm-5.3-flash`, `apex-flash` |
| `glm-5.3` | `glm-5.3` |
| `deepseek-v4.1-flash` | `deepseek-v4.1-flash` |
| `deepseek-r1` | `deepseek-r1` |
| `inkling-2-mini`, `inkling-2-small` | the same text |
| `ornith-1.5-35b-a3b` | `ornith-1.5-35b`, `tiel-coder` |
| `ornith-1.5-9b`, `ornith-1.5-122b` | the same text |
| `ergo` | `/ergo` |
| `gpt-oss-120b`, `gpt-oss-20b` | the same text |
| `gemma-4-31b`, `gemma-4-26b-a4b`, `gemma-4-12b`, `gemma-4-e4b` | the same text |
| `nemotron-3.5-super-120b-a12b` | `nemotron-3.5-super` |
| `nemotron-3.5-lightning-30b-a3b` | `nemotron-3.5-lightning` |
| `nemotron-nano-9b` | `nemotron-nano-9b` |
| `minimax-m3.1-flash` | `minimax-m3.1-flash` |
| `foundation-sec-8b`, `vulnllm-r-7b`, `whiterabbitneo-v3-7b` | the same text |

A model of a new base gets a new family name and a new row in this table.

`arch` is `moe` (mixture of experts) or `dense`. It is decided per family. A
family is `moe` when any of its repos meets one of these conditions:

- The repo id contains an active-parameter suffix such as `-A3B` or `-A12B`.
- The tags contain `moe` or `mixture-of-experts`.
- The family is one of: `glm-5.3`, `glm-5.3-flash`, `deepseek-v4.1-flash`,
  `deepseek-r1`, `ergo`, `inkling-2-mini`, `inkling-2-small`,
  `qwen3.8-flash-next`, `qwen3-coder-next`, `gpt-oss-120b`, `gpt-oss-20b`,
  `minimax-m3.1-flash`. This list comes from the model cards and from the
  agent's own knowledge.

`data/builds.csv` has one row per build that can be downloaded from a repo, and
`data/files.csv` has one row per file of a build. Both files are generated. Do
not edit them by hand.

- `python3 tools/builds.py REPO ...` refreshes the rows of the named repos. It
  keeps the other rows, except those of a repo that is no longer in
  `data/models.csv`, and it prints the name of each repo that it drops.
- `python3 tools/builds.py` regenerates every row. It takes about three minutes.

The script needs `curl` and makes anonymous requests only. When a request
fails, the script stops and changes neither file.

| Column | Rule |
|---|---|
| `model` | The repo id, as in `data/models.csv` |
| `build_file` | The file name of the build without its shard suffix, or `whole repo` |
| `format` | `gguf` when the build has a `.gguf` file. Otherwise `exl3` when the repo id or the tags contain `exl3`. Otherwise `safetensors` when the build has such a file. Otherwise `other`. |
| `build_gib` | Total size of every file of the build |
| `table_gib` | Size of the lookup table inside the build. Zero when there is none. |
| `table_basis` | How `table_gib` was found. See below. |
| `revision` | The commit of the repo when the script read it. Every build of a repo has the same value. |

`data/files.csv` has these columns:

| Column | Rule |
|---|---|
| `model`, `build_file` | The build the file belongs to, as in `data/builds.csv` |
| `path` | The path of the file inside the repo |
| `bytes` | The size of the file |
| `sha256` | The SHA-256 that the Hub publishes for the file. Empty for a small file that is not stored with Git LFS. |

The builds of a repo are the groups of steps 1 and 2 in 11.9. When two groups
have the same file name, keep the one with the shorter path. With zero groups
or one group, the repo has one build named `whole repo`.

The lookup table is the tensor `per_layer_token_embd.weight` when it is
larger than 4 GiB. This is the tensor that llama.cpp reads from disk on
demand: its source marks only this tensor kind for on-demand reading, and its
default applies that to tensors above 4 GiB (`src/llama-model-loader.h`,
`src/llama-model-loader.cpp`). The script reads the tensor list from the
header of each GGUF file with HTTP range requests (`tools/gguf.py`). It does
not download the file. It reads the file at the commit in `revision`, and it
reads at most the first 256 MiB.

The script reads every GGUF file of a build that has 1 MiB or more, because
each shard of a split build lists only its own tensors. Four split builds were checked shard by
shard on 2026-12-11. In each one the first shard holds the metadata and at
most three tensors. The three builds that have a table hold it in a later
shard.

A header cannot be read when the Hub answers 401 or 403 for the file, which
happens for a gated repo, or when the file is not a valid GGUF file. A request
that fails in another way, such as a time-out or the answer 429, stops the
script.

| `table_basis` | Meaning |
|---|---|
| `gguf header` | The table size was read from the headers of this build's files. |
| `no table in gguf header` | The smallest build of the repo was read and has no such tensor. A repo holds one model, so its other builds have none either. |
| `not gguf` | The build has no GGUF file. `table_gib` is 0. |
| `assumed: smallest table measured in the family` | The header cannot be read. The value is the smallest table measured in another repo of the same family. The real table is that size or larger. |
| `header not readable` | The header cannot be read and no table was measured in the family. `table_gib` is 0. |

State on 2026-12-11: 575 builds. 99 have a measured table, 426 have no table,
46 are not GGUF, and 4 builds of two gated repos use the assumed value.

### 11.12 `data/engines.csv` and `data/support.csv`

`data/engines.csv` has one row per inference engine. The program reads only the
`engine` column. The other columns describe the engine for readers.

| Column | Content |
|---|---|
| `engine`, `repo_url` | Name and source repository |
| `platforms` | The systems and GPUs the engine documents |
| `loads` | The files the engine loads, in words |
| `source` | The documents these statements come from |

`data/support.csv` says which builds an engine loads. It has one row per engine
and model family. An engine can have several rows for one family.

| Column | Rule |
|---|---|
| `engine` | A name from `data/engines.csv` |
| `family` | A `family` value from `data/models.csv`, or `*` for every family |
| `formats` | The build formats the row covers, separated by `;` |
| `publishers` | The publishers whose files the engine loads, separated by `;`. A publisher is the part of the repo id before the slash. `*` means every publisher. |
| `apple` | `yes` when the engine documents these files on Apple Silicon. Otherwise `no` or empty. The program refuses any other text. |
| `cpu_only` | `yes` when the engine documents these files without a GPU. Otherwise `no` or empty. The program refuses any other text. |
| `methods` | The methods of section 12.1 that the engine offers for these files, separated by `;`. Empty when it only loads them. |
| `source` | The document that states this |

An engine loads a build when one of its rows matches the family, the format,
the publisher and the machine. Write `*` in `publishers` only when the
engine's documentation says that it loads other people's files of that model.
When it names specific publishers, list those. Add a row only for what the
documentation states, and name the document in `source`. A new method name or
format name also needs a change in `crates/oracle-core/src/catalogue`.

## 12. Running a model that is larger than memory

`sea-oracle analyse` lists the builds a machine can run natively, and the builds
it can run with one of four methods. This section holds the methods, the
engines and the rules of the command. [`docs/analyse.md`](docs/analyse.md)
shows its output and its options.

### 12.1 The methods

| Method | What it does | Where it is documented |
|---|---|---|
| `table-on-disk` | Qwen4-35B-A3B, Qwen3.8-Flash-Next and DeepSeek-V4.1-Flash carry a large lookup table, which the cards call the n-gram, PLE or Engram table. A token reads only a few rows of it. The engine reads those rows from the SSD and does not load the table. | llama.cpp `--lazy-mode`: "read the rows of such tensors from disk on demand instead of keeping them resident". Strata `--ple-io direct`: "The n-gram table is read unbuffered from the SSD." ds4: "Engram rows are read directly from the file as needed in every mode". ExLlamaV3 `EXL3_NGRAM_STREAM`, on by default. |
| `experts-in-ram` | A mixture-of-experts model uses a few experts per token. The engine keeps the most-used experts in GPU memory and the others in system RAM. | llama.cpp `--n-cpu-moe N`: "keep the Mixture of Experts (MoE) weights of the first N layers in the CPU". Strata `--expert-cache`. Project Maya: "keeps the experts your conversation uses most on the GPU, the next ones in RAM and the rest on your NVMe SSD". ExLlamaV3 `--moe_cpu_offload`, marked experimental. |
| `layers-in-ram` | For a dense model. The layers that do not fit in GPU memory run from system RAM. | llama.cpp `--n-cpu-ffn N`: "keep the dense FFN weights of the first N layers in the CPU". |
| `ssd-streaming` | The experts that fit in neither GPU memory nor RAM are read from the SSD while the model runs. This is the slowest method. | ds4 `--ssd-streaming`: "keeps a bounded cache of routed experts and reads missing experts from the GGUF. It trades speed for capacity". Strata `--mmap-experts`: "With a small GPU most experts come from the SSD and it is much slower". Project Maya, on DeepSeek-V4.1-Flash: "any amount of memory: what VRAM and RAM don't hold is read from the SSD". llama.cpp has no such option. |

### 12.2 The engines and the files they load

An engine counts for a build only when its documentation says it loads that
build. This table summarises `data/engines.csv` and `data/support.csv`.

| Engine | Files it loads | Runs on | Builds of this catalogue |
|---|---|---|---|
| [llama.cpp](https://github.com/ggml-org/llama.cpp) | Any GGUF file of an architecture it implements | CPU, Apple Silicon, NVIDIA, AMD, Intel | Every GGUF build |
| [Strata](https://github.com/Niko1221/Strata) | Its own packs, listed GGUF files, and other GGUF files of a model it runs: "Your own fine-tunes, merges and other quantizations of a model Strata runs work too" | NVIDIA, AMD, Intel Arc on Linux. Apple Silicon for its listed files only. No CPU-only mode. | GGUF builds of Qwen4-35B-A3B, Qwen3.8-Flash-Next, Qwen3.6-35B-A3B, Ornith-1.5-35B-A3B and Inkling-2-Mini, on a PC with a GPU |
| [Project Maya](https://github.com/mw00/project-maya) | Its own files, named third-party builds, and any GGUF file of GLM-5.3-Flash and Qwen4-35B-A3B | NVIDIA and AMD. Apple Silicon is experimental and for GLM-5.3-Flash only. CPU-only for Qwen4 only. | GGUF builds of Qwen4 and GLM-5.3-Flash, the orcarouter DeepSeek build, and EXL3 builds of GLM-5.3-Flash, DeepSeek-V4.1-Flash and MiniMax-M3.1-Flash |
| [ExLlamaV3](https://github.com/turboderp-org/exllamav3) | EXL3 files of the architectures in its table | NVIDIA, and AMD on Linux | EXL3 builds of Qwen4, Qwen3.8-Flash-Next, GLM-5.3-Flash and Inkling 2 |
| [TensorFold](https://github.com/ashhart/TensorFold) | The checkpoints in its supported-models table. No GGUF files. | Apple Silicon, some NVIDIA cards, AMD | The two NVIDIA Nemotron 3.5 NVFP4 repos |
| vLLM and SGLang | Safetensors weights | NVIDIA server GPUs on Linux | Every safetensors build. This row comes from the model cards of the lab repos and was not checked for each repo. |
| [ds4](https://github.com/antirez/ds4) | Only its own files: "you need to use the GGUF files the project produces" | Apple Silicon, some NVIDIA cards, Strix Halo | None. Its files are in the `antirez` repos, which are not in `data/models.csv`. |
| [Basalt](https://github.com/jesdga95/basalt) | Only `.basalt` packs: "A model is one `.basalt` file" | NVIDIA Blackwell GPUs | None. No build here has that format. |

The rows come from the documentation of the engines, read on 2026-12-11. I
ran none of the engines. I checked 34 of the quotes against the documents, and
all 34 were present.

Strata accepts other people's files without checking them. Its documentation
says a matching name is "not a compatibility verdict". A build listed with
Strata can still fail to load there.

### 12.3 The rules that `sea-oracle analyse` applies

Memory a model can use:

| Machine | GPU pool | RAM pool |
|---|---|---|
| CPU and GPU share one memory pool (Apple Silicon, or `--shared`) | RAM minus 8 GiB | none |
| GPU with its own memory | GPU memory minus 1.5 GiB for each card of up to 16 GiB, and 1 GiB for each larger card | RAM minus 6 GiB |
| No GPU, or a GPU whose memory is not above the GPU reserve | RAM minus 6 GiB, used in place of GPU memory | none |

A GPU whose memory is not above the GPU reserve has no usable memory. The
machine then counts as a machine without a GPU: an engine that needs a GPU is
not named for it, and the report says that the models run on the CPU.

Every build also needs memory for the context cache and compute buffers: 2 GiB
by default. `--reserve`, `--gpu-reserve` and `--context` replace the three
defaults. A smaller reserve lets a larger build pass. The command does not
check that the system still has enough memory with that reserve. The values in
use are written to the saved list of section 13.1.

For each build and each engine that loads the build on this machine, the
command tries these ways in order. The first way that works is the result.

1. **Runs natively.** Build size plus context fits in the GPU pool.
2. **Runs with the lookup table on disk.** The build has a table, the engine offers
   `table-on-disk`, and build size minus `table_gib` plus context fits in the
   GPU pool.
3. **Runs with experts or layers in system RAM.** The engine offers
   `experts-in-ram` for a `moe` model or `layers-in-ram` for a `dense` model,
   and the build fits in the GPU pool and the RAM pool together. The table is
   left out of the size only when the engine also offers `table-on-disk`.
4. **Runs with experts streamed from the SSD.** The model is `moe` and the engine offers
   `ssd-streaming`.
5. **Does not run.** This is also the result when no engine loads the build.

The result for a build is the best result over all engines. The report names
the engines that reach it.

The report has one group per way. For each of ways 1 to 3 it shows the largest
build of the model that works in that way, because a larger build keeps more
precision. A model can therefore be in several groups: with a small build
under "runs natively" and with a larger build under a fix. Way 4 is shown only
when no build works in ways 1 to 3, and then with the smallest build. A model
that does not run shows the reason: "too large for the memory of this
machine", or "no engine loads this file on this machine" when no row of
`data/support.csv` covers the build on the machine.

### 12.4 Basis of the fixed values

| Value | Basis |
|---|---|
| 8 GiB kept on shared memory | Strata's planner for Qwen4 uses `UMA_RESERVE_GIB = 8.0`. Project Maya says "keep about 16 GB for the system" for its larger models, and keeps 8 GB or a tenth of the memory for another model. Measured on a 24 GiB Apple M4 Pro: Metal's recommended working set is 17.76 GiB, so macOS itself keeps 6.24 GiB. |
| 6 GiB of RAM kept beside a separate GPU | Strata's planner uses `OS_RESERVE_GIB = 6.0`. Project Maya "pins most of the free RAM (all but about 6 GB)". Basalt's default is lower, 2 GiB. |
| 1.5 or 1 GiB of GPU memory kept | Strata's app keeps "1536 MiB on a card of 16 GB or less that drives a display (1024 MiB on a larger card)". Basalt keeps 128 to 256 MiB. |
| 2 GiB for the context | The engines document the cache size per token. Qwen4-35B-A3B needs 10,560 bytes, which is 0.32 GiB at 32K tokens (Strata). Qwen3.8-27B needs 64 KiB in FP16, which is 2 GiB at 32K tokens (Basalt). So 2 GiB covers a 32K context for the models that fit one GPU. A longer context needs `--context`. |

### 12.5 Checks against published numbers

| Published statement | Result of the command |
|---|---|
| The dealignai card: its Qwen4 Q4_K_M build runs on a 24 GB GPU with the table on disk. | Agrees. For `--vram 24` it lists that build under "Runs with the lookup table on disk" with 20.6 GiB in memory. The table in that file measures 14.3 GiB. |
| Project Maya's memory table: the orcarouter DeepSeek "Mix-128G" build needs 114 GB to hold the whole model, which is 106.2 GiB. | Agrees. The command computes 105.6 GiB. |
| A [third-party report](https://github.com/wiseaser/qwen4-35b-on-8gb-vram-80toks): Qwen4-35B-A3B on an 8 GB GPU with 32 GB of RAM, experts in RAM. | Agrees. For `--vram 8 --ram 32` the Qwen4 builds are under "Runs with experts or layers in system RAM". |
| Project Maya's memory table: the Mia-AiLab MiniMax EXL3 build needs 250 GB, more than its 197 GB of files. | Disagrees. The command counts the file size, 183.2 GiB. It is too low for this build on this engine. |

### 12.6 Speeds that the engines publish

The command does not predict speed. These figures are from the engines'
documentation, each with the hardware it names.

| Engine and model | Hardware | Speed |
|---|---|---|
| Basalt, Qwen4-35B-A3B NVFP4 | RTX 5090 | 313 tokens/s |
| Strata, Qwen4-35B-A3B Ultra pack | RTX 3090 24 GB, 96 GB RAM | 92 tokens/s |
| ds4, Qwen4-35B-A3B Q4, table on disk | M5 Max | 69 tokens/s |
| Strata, Qwen3.6-35B-A3B Q4, most experts on the CPU | RTX 3060 12 GB | 60 tokens/s |
| ds4, Qwen3.8-Flash-Next Q2 with SSD streaming | M1 Max 32 GiB | 8.4 tokens/s |
| Project Maya, DeepSeek-V4.1-Flash EXL3 with experts on the SSD | RTX 3090, 64 GB RAM | 4 to 5 tokens/s |

### 12.7 Limits

- **Estimates, not measurements.** The command compares sizes. It does not run
  a model.
- **GPU vendor and generation are not checked.** An engine row can need an
  NVIDIA card of a certain generation. The command knows only whether the
  machine is an Apple Silicon Mac, has a GPU with usable memory, or has none.
- **Engine memory can differ from file size.** Section 12.5 shows one EXL3
  build that needs more memory in Project Maya than its files take.
- **One repo lacks its table.** The GGUF shards of
  `AtomicChat/DeepSeek-V4.1-Flash-1017-Uncensored-GSQ-RCO-GGUF` hold no lookup
  table. The model needs one from another repo, about 103 GiB, which
  `build_gib` does not count.
- **Four builds use an assumed table size.** They are in two gated repos
  whose headers cannot be read without a login.
- **Detection is partial.** The command detects memory on macOS and Linux,
  NVIDIA GPUs through `nvidia-smi`, and AMD GPUs on Linux. For Intel GPUs
  and shared-memory machines other than a Mac, pass `--vram` or `--shared`.
  Windows is not supported: no release is built for it, and the program
  has no code for it.
- **The memory of several cards is added up.** An AMD card whose memory is
  not above 1.5 GiB, the GPU reserve of a small card, is left out of the sum,
  because it has no usable memory by itself. This keeps an integrated GPU
  with a small memory carve-out out of the sum. An integrated GPU with a
  larger carve-out is still added to the other cards. AMD cards are not
  counted when `nvidia-smi` reports a card.
- **A system tool has 10 seconds.** The program runs `sysctl`, `nvidia-smi`,
  `df` and `mount` to detect the machine and its disks. A tool that does not
  end in that time is stopped, and its value counts as not detected. The
  limit is there for a `df` on a network disk that does not answer.
- **Not every path was run.** The command was run on macOS with Apple Silicon,
  and on Linux without a GPU. The owner of the project ran it on 2026-12-11
  on a Linux laptop with a GPU, and reports that it works. Which of the two
  detection paths that was, NVIDIA or AMD, is not recorded here: the other
  one follows the documentation of its driver and was not run. On a Mac the command reads
  `sysctl -n hw.optional.arm64` to find Apple Silicon, so that the x86_64
  build finds it too. That request prints `1` under Rosetta on an Apple M4
  Pro. The x86_64 build itself was not run, and no Intel Mac was tested.
- **The safetensors row is not checked per repo.** It says vLLM and SGLang
  load every safetensors build, because the lab model cards name those
  servers.

## 13. Downloading

`sea-oracle download` fetches builds from Hugging Face. It uses the list
that `sea-oracle analyse` saves, or assesses this machine on the fly when
there is no saved list. A large file comes by BitTorrent first when a
torrent mirror holds it (section 13.11). `sea-oracle verify` checks the
downloaded files again (section 13.6), and `sea-oracle update` fetches the
files that changed on Hugging Face (section 13.7). The pages in [`docs`](docs/README.md) show the
output and the options of each command.

When there is no saved list, `download` uses detected hardware and the
default memory settings of section 12.3. This assessment does not write a
saved list or replace custom settings. `analyse` can save an assessment
and is the way to supply memory sizes manually.

### 13.1 The saved list

`sea-oracle analyse` writes the builds that run on the machine to
`~/.sea-oracle/supported.csv`. The folder is `SEA_ORACLE_HOME` when that
environment variable is set. The file starts with comment lines that describe
the device, followed by CSV:

```text
# sea-oracle saved list, version 2, sea-oracle 0.0.5
# device: Apple M4 Pro
# os: macos
# arch: aarch64
# ram_gib: 24.000
# vram_gib: 0.000
# shared_memory: yes
# reserve_gib: 8.000
# gpu_reserve_gib: 0.000
# context_gib: 2.000
# memory_detected: yes
list,model,build_file,fit,memory_gib,engines
essential,JonathanColetti/Qwen3.8-27B-Uncensored-GGUF,Qwen3.8-27B-Uncensored-noMTP-IQ4_XS.gguf,native,14.0,llama.cpp
```

The first line names the version of the program that wrote the file. The
list holds builds of the catalogue of that version, and another version can
have other builds, so `download` reads only a list of its own version and
asks for `sea-oracle analyse` otherwise.

| Device line | Meaning |
|---|---|
| `device` | The CPU or system name that was detected |
| `os`, `arch` | The operating system and CPU architecture of the program that wrote the file |
| `ram_gib`, `vram_gib` | System memory, and the memory of all GPUs together |
| `shared_memory` | `yes` when CPU and GPU share one memory pool |
| `reserve_gib`, `gpu_reserve_gib`, `context_gib` | The reserves of section 12.3 that were in use |
| `memory_detected` | `no` when `--ram`, `--vram` or `--shared` was given |

| Column | Meaning |
|---|---|
| `list` | `essential` or `supported` |
| `model`, `build_file` | The build, as in `data/builds.csv` |
| `fit` | How the build runs: `native`, `table-on-disk`, `split-with-ram` or `ssd-streaming` |
| `memory_gib` | The memory the build occupies. Empty for `ssd-streaming`. |
| `engines` | The engines that run the build with this fit, separated by `;` |

The rows with `list` = `essential` come first. They are the builds that run of
the models flagged essential in `data/models.csv`. The rows with `list` =
`supported` are every other build that runs. A build that does not run is not
saved.

**The device check.** The list is valid for one device. `sea-oracle download`
detects the device it runs on and compares it with the device lines: `device`,
`os`, `arch`, `shared_memory`, and `ram_gib` and `vram_gib` within 0.05 GiB.
The reserves are settings and are not compared. When the devices differ, the
command names both and stops. `--any-device` lets it continue, for a list
that was made for another machine on purpose. A file without the version line
is refused, with the advice to run `sea-oracle analyse` again.

### 13.2 What can be selected

Every model of the catalogue can be downloaded:

- A model with builds in the saved list is offered with those builds. When
  several of its builds run, the first one has the best fit.
- A model without a saved build is offered with the build named in
  `one_build_file`, and is marked as not running.

| Option | Selects |
|---|---|
| `--essential` | The first build of each essential model that runs |
| `--supported` | The first build of each model that runs |
| `--all` | The first build of every model, also of those that do not run |
| none of the three | Opens the selection screen with no builds selected, unless reviewing a stopped download |

`--usecase` limits each of these to one kind of model:

| `--usecase` | `category` in `data/models.csv` |
|---|---|
| `security` | `security-tuned` |
| `coding` | `uncensored` and `stock` |
| `all` (the default) | every category |

### 13.3 The selection screen

The screen has four parts:

| Part | Content |
|---|---|
| Header | The device, the download location with its free space, the selection totals and hidden count, the use case, and the search and memory filters |
| List | Shown builds, in three groups: `Essential models that run`, `Other models that run` and `Models that do not run`. Each heading counts selected shown builds. |
| Details | The build under the cursor: the repo id, the file with its format, file count and size, how it runs with its memory and engines, the model's category and likes with their source (section 13.9), and its credibility and publisher status |
| Keys | The keys of the table below |

Each row identifies the model, build, disk size and fit. Compact rows omit
the publisher prefix, not the build variant. The screen highlights the
cursor. It needs at least 60 columns and 12 rows. Smaller windows do not
accept actions on the hidden list. Wide windows can show details beside
the list; in short windows, `i` opens details separately.

| Key | Effect |
|---|---|
| Up, Down, PageUp, PageDown, Home, End | Move through the list. `k`, `j`, `g` and `G` also work. |
| Space | Select or deselect the build under the cursor |
| `e`, `s`, `a` | Apply the essential, supported or all preset to shown builds, selecting the first shown build of each eligible model. Hidden selections stay. |
| `n` | Deselect everything, including hidden selections |
| `z` | Undo the previous selection change |
| `i`, `?` | Show details or shortcut help |
| `u` | Show the next use case without changing existing selections |
| `/` | Search repo ids, build names and files as you type, without regard to case. Enter keeps the filter, Esc cancels, and an empty search clears it. |
| `f` | Toggle showing only builds that fit natively in memory. Like search, it does not remove existing selections. |
| `l` | Edit the download location. Enter accepts, Esc cancels. A leading `~` is the home folder. |
| Enter | Review the selection |
| `q` or Esc | Leave without a download |
| Ctrl-C | Stop the command, also while the location is edited. It exits with code 130, as Ctrl-C does at a prompt and on the live screen. |

Enter opens Review. It checks the actual plan and destination as in section
13.4, considering files already there. It shows the blocker without
discarding the selection. The user can remove a build, go back to edit the
destination, or change permitted transport and token options before starting.
Review includes hidden selections and discloses torrent uploads and address
visibility. It shows the highlighted build's full filename and where to
request access for a gated repo. Esc returns to Browse without starting.
`--yes` skips confirmation but leaves a blocked plan editable; `--dry-run`
prints the plan and stops.

`--no-tui` uses line-oriented selection and review. If input or output is
not a terminal, use a preset or resume a detected stopped download. Pass
`--yes` to fetch without prompts; a dry run does not need it. On success,
the command prints the result, local model paths and launch instructions
where supported. For a split GGUF the example uses the first shard, and an
outdated memory fit does not produce a launch example. It does not start
inference.

### 13.4 How a file is fetched

- **Pinned.** A file is requested at the commit in the `revision` column, with
  the address `https://huggingface.co/REPO/resolve/REVISION/PATH`. A later
  change of the repo does not change what is downloaded.
- **Location.** A file goes to `LOCATION/publisher/model/path`. The default
  location is `~/.sea-oracle/models`. `--dir` or the screen changes it.
- **Attached disks.** `--disk NAME` sets the location to the folder
  `sea-oracle/models` on the attached disk with that name, in `download`,
  `verify`, `update` and `seed`. Without a name it takes the only attached
  disk, and with several disks it lists them and stops. An attached disk is
  a file system that is on a device (`/dev/...`), is not mounted read-only,
  and is mounted below `/Volumes` (macOS) or below `/media`, `/run/media` or
  `/mnt` (Linux). The mounts are read from `mount` on macOS and from
  `/proc/mounts` on Linux. The name of a disk is the last part of its mount
  point, compared without the case of ASCII letters.
- **File size.** The command stops before it starts when the location is on
  a FAT file system (`msdos` on macOS, `vfat` on Linux) and a file that is
  still to fetch has 4 GiB or more. Microsoft gives 4 GiB as the largest
  file of FAT32, and 2^64 - 1 bytes for exFAT
  ([File System Functionality Comparison](https://learn.microsoft.com/en-us/windows/win32/fileio/filesystem-functionality-comparison),
  read on 2026-12-11). The file system of the location is the one that
  `df -P -k` names for it. `update` makes the same check for the files that
  it is about to fetch.
- **Paths.** A path from the catalogue that has `..`, a root or a backslash is
  refused, so that no file is written outside the location. A path with an
  ASCII control character, such as a line break or a tab, is refused too. A
  path is written into the config that `curl` reads line by line, where a
  line break would end the value and start another option, such as a second
  output file. It is also written into the record, where a line break would
  start a new row. The same rule holds for a repo id.
- **Values for `curl`.** Every address and file name in the config of `curl`
  is written in double quotes, with a backslash, a quote, a line break, a
  carriage return and a tab as the sequences `\\`, `\"`, `\n`, `\r` and
  `\t`, which `curl` reads inside double quotes (curl manual, `--config`).
  So a location that the user names with such a character stays one value.
  Checked on 2026-12-11 with curl 8.7.1: a value with a raw line break made
  `curl` write a second file from a second address, and the same value with
  `\n` gave one file with the line break in its name.
- **Space.** The bytes still to write are those of the files that are not
  there, less their partial data, and less the data of a torrent only when a
  torrent can deliver them: not with `--no-torrent`, because a file that
  comes over HTTPS starts again.
- **Space, in a dry run.** `--dry-run` prints the plan and then ends with
  the same refusal and exit code 1, as the other refusals of a dry run do.
- **Space.** The command stops before it starts when the bytes still to write
  are more than the free space of the location. For a file that is not
  there, these are its size less the data that an earlier run left: the
  `.part` file, or the data of a torrent in `.torrents` (section 13.11),
  whichever is larger. A download that was stopped can therefore continue on
  a location that has room for the rest only. For the data of a torrent, the
  space that the file occupies is counted and not its length, because the
  torrent client gives a file its full length before the data arrives.
  `update` makes a check of its own (section 13.7).
- **One command at a time.** `download`, `update` and `verify --repair` lock
  `.lock` in the location while they fetch, and read the record again under
  the lock. A second command that writes to the same location stops with a
  message. Two commands would each save their own copy of the record, and
  the rows of one would be lost. The system releases the lock when the
  command ends in any way. On a file system without locks, the location is
  used without one. `verify` without `--repair` only reads. When it finds a
  problem while another command holds the lock, it says so, because
  `download` would then refuse the location. `seed` reads its files without
  the lock, and takes it only to write the torrent file of a repo.
  `download` takes the files of each build from the record that it reads
  under the lock, so a file that `update` moved to a newer commit while
  `download` waited for its question or its token is not fetched at the
  old commit. `update` stops when the record changed while it waited, and
  asks to be run again. A command that only looks at the lock, as `verify`
  and the offer of a stopped download do, holds it for an instant; a
  command that starts in that instant asks for it once more after 100
  milliseconds. A location whose lock is held has a download that runs, and
  is not offered as stopped. Writing the empty file after a no takes the
  lock as well.
- **A download that was stopped.** Before it fetches, `download` writes
  the repo id and name of each selected build to `download.pending` in the
  location, and its absolute path to `last-location` in `SEA_ORACLE_HOME`,
  so that a run from another folder finds it. It creates the home if needed
  and reports a failure to save the location before fetching. A relative
  `--dir` is taken from the current folder. It removes `download.pending`
  when no file failed. A run without a preset looks for that file first, in
  the location of the options and, without `--dir` and `--disk`, in the
  location of the last download. On a terminal, the command names the builds
  and asks whether to review them. The
  answer is `y`, `yes`, `n` or `no` in any case, or an empty line for yes;
  another answer is asked again, and the end of the input ends the command
  without an answer. With yes or `--yes`, these builds are the selection and
  selection screen does not open. The command shows the plan and asks
  separately before fetching (unless `--yes` was given). Declining the
  plan leaves the pending download in place. The builds can continue even
  when the saved list no longer holds them, as after `analyse` with other
  options.
  Answering no to the review offer clears the note, so the download is not
  offered again. A run with a preset does not look for it: the same preset
  selects the same builds again. It keeps the builds of another stopped
  download of the location in the file, and leaves them there when it ends.
  Builds that the catalogue no longer has are left out, and the command says
  how many. When none is left, the file is written without a build as after
  a no. `--dry-run` writes neither. A location without the file has no
  stopped download.
- **Resume.** The data is written to a file ending in `.part`. A file that is
  already complete is skipped, and a partial file is continued. An
  interrupted download can be run again. A partial file that is larger than
  the file is removed before the file is fetched, because it cannot be
  continued: for a request that starts after the end of a file, Hugging Face
  answered HTTP 416 and `curl` left the partial file as it was (measured on
  2026-12-11 with curl 8.7.1).
- **Check.** The `.part` file gets the name of the file only when its size
  equals `bytes` and its SHA-256 equals `sha256` in `data/files.csv`. Data
  with another SHA-256 is removed and the file is reported as failed, so that
  the next run fetches it again. A file without a recorded SHA-256 is checked
  by size only. A file that was already there is not hashed again. The data
  is synced to the disk before it gets the name, so that a power cut cannot
  leave a file with the right name and size and without its data.
- **No data for 120 seconds.** `curl` has no limit for a connection that
  stays open and sends nothing. The command watches the bytes on disk, and
  stops `curl` when they do not grow for 120 seconds. The files that were
  being fetched are reported as failed, their `.part` files stay, and the
  next run continues them.
- **Failed files.** A failed file is reported with its reason, including the
  error of the system, such as "No space left on device". For the exit codes
  of `curl` that a download meets most often (6, 7, 18, 23, 28, 35, 56, 60),
  the line says what the code means (curl manual, "EXIT CODES").
- **Record.** The files are written to the record of the location (section
  13.5).
- **Program.** `curl` does the transfers. It must be version 7.75 or newer:
  the command uses `--parallel`, which `curl` has since 7.66, and the
  `exitcode` value of `--write-out`, which it has since 7.75 (curl manual,
  "Added in"). `download` and `update` read the version from
  `curl --version` before they fetch, and stop for an older one. `curl` is
  started with `-q` as its first argument, so it does not read `~/.curlrc`,
  whose options could change the output that the command parses (curl
  manual, `--disable`). A proxy is still taken from the environment
  variables that `curl` reads.
- **Small files together.** A file under 32 MiB is a small file. When a build
  has two or more of them, they are fetched first, by one `curl` process that
  fetches up to eight files at the same time. A file of 0 bytes is created
  without a request. Measured with 24 files of 313 KiB together: 0.67 seconds
  per file with one `curl` process per file, and 0.05 seconds per file this
  way.
- **Torrent first.** A large file of a repo that allows it is fetched by
  BitTorrent first when a torrent holds it (section 13.11). The checks of
  this section apply to that data too.
- **One stream per large file.** Every other file is fetched alone, one after
  the other. Measured on 2026-12-11 on one connection, with 384 MiB of one
  GGUF file: 32 MiB per second with 1 stream, and 23, 28 and 29 MiB per second
  with 4, 8 and 16 connections. Two other download networks gave 26 and 28
  MiB per second on the same connection, so the connection was the limit. A
  faster connection was not measured.
- **Progress.** `curl` draws nothing. The command shows the bytes done of
  the whole download, the speed of the last 10 seconds and the time that is
  left. No speed is shown while small files are fetched. On a terminal this
  is part of the live screen (section 13.12). With `--plain`, and after the
  user detached from the screen, it is one line that is redrawn in place.
  When the output is not a terminal, the progress is not shown.

### 13.5 The record of downloaded builds

`sea-oracle download` writes a record of the files that it puts into a download
location. `sea-oracle verify` and `sea-oracle update` read the record. They do not
read the list that is built into the program, so they also work for a build
that a later catalogue no longer holds.

The record is the file `installed.csv` in the location itself:

```text
# sea-oracle installed builds, version 1
model,build_file,revision,path,bytes,sha256
publisher/model,whole repo,292bf1efc06ba39567da7351f2ad7a522afa3959,config.json,2182,880d77cb…
```

| Column | Meaning |
|---|---|
| `model`, `build_file` | The build that the file belongs to, as in `data/builds.csv` |
| `revision` | The commit of the repo that the file was fetched at |
| `path` | The path of the file inside the repo. The file is at `LOCATION/model/path`. |
| `bytes` | The size of the file |
| `sha256` | The SHA-256 that the file must have |

- **No path of the machine.** The record holds only paths inside the
  location. A location on a disk that is moved to another machine still
  describes its own content. A path of the record that has `..`, a root, a
  backslash or a control character is refused, as for the catalogue.
- **When it is written.** `download` records the files of a build before it
  fetches the build, and again after it. A download that is interrupted leaves
  a record, so `verify` reports the files that are missing. `update` records a
  file when it has replaced it.
- **How it is written.** The text goes to the file `installed.csv.part`,
  which then takes the name `installed.csv`. A command that is stopped while
  it writes, and a disk that is full, leave the record as it was. The saved
  list, the saved likes and the torrent file of a repo are written in the
  same way. The data is synced to the disk before the rename, so that after
  a power cut the name does not stand for an empty file.
- **The SHA-256 of a file in Git LFS** is the value that Hugging Face
  publishes. `download` compares it before the file gets its name.
- **The SHA-256 of any other file** is computed from the downloaded file on
  this machine, because Hugging Face publishes none. It shows a later change
  of the file. It does not show that the download was right. Until the file
  is fetched, the field is empty.
- **The record takes the place of the catalogue.** For a recorded file,
  `download` uses the commit, the size and the SHA-256 of the record. A file
  that `update` moved to a newer commit is therefore not fetched again at the
  commit of the catalogue.
- **A location without a record.** A version before the record wrote none.
  Run the same `download` command again: it skips the files that are there
  and records them. A file in Git LFS gets the SHA-256 of the catalogue
  without being hashed, and `verify` then checks it.
- **Another version.** A file without the version line is refused. One that
  starts with the version line of another version is a record of another
  version. Any other file, also an empty
  one, is no record: the command says so, and that moving the file out of
  the location and running the same `download` command again records the
  files that are there.
- **Written as a whole.** The record is written to `installed.csv.part`,
  synced to the disk, and then renamed, so a command that is stopped or a
  full disk leaves the record as it was. The saved list and the saved likes
  are written in the same way.
- **Control characters.** A row with a control character in a field is
  refused, for the record, the saved list and the saved likes. Such a file
  can come from another machine on a disk, and its texts are printed.

### 13.6 Checking the files again

`sea-oracle verify` checks every file of the record of a location (section
13.5), at any later time. It makes the comparison that `download` makes for a
fetched file: the size first, and then the SHA-256 when the record has one.

| Result | Meaning |
|---|---|
| `verified` | The file has the recorded SHA-256. |
| `size only` | The file has the recorded size, and the record has no SHA-256 for it. This is the case only for a file whose download did not finish. |
| `missing` | The file is not there. |
| `wrong size` | The file does not have the recorded size. |
| `wrong SHA-256` | The file has the recorded size and another SHA-256. |

A file that cannot be read, for example for a missing permission, counts as
failed with the error of the system as its reason, and the other files are
still checked.

The command ends with exit code 1 when a file is missing, wrong or not
readable. `verify`, `update` and `seed` also end with exit code 1 when the
location is not a folder, so that a path with a typing error or a disk that
is not attached does not pass as "nothing to check". By default, `verify`
only reads.

`verify --repair` offers to fetch only files that are missing or have the
wrong size or SHA-256. It does not replace an unreadable file or a file that
passes by size alone. After confirmation (or `--yes`), it locks the location,
rechecks the record and failures, and fetches from each file's recorded
Hugging Face revision. It checks a staged replacement before renaming it over
the original. A failed file without a recorded SHA-256 is fetched from scratch,
checked by size, and given a recorded SHA-256 for future checks. Declining repair
or leaving a failure unresolved returns exit code 1.

The SHA-256 that Hugging Face publishes is the value `lfs.sha256` of its API,
which is present for the files that the Hub stores with Git LFS. Of the 3,656
files in `data/files.csv`, 2,867 have it. The other 789 are small files such
as configs and tokenizers. The largest of them has 9.5 MiB, and together they
have 262 MiB, which is 0.001% of the bytes. For these files the record holds
the SHA-256 that was computed when the file was downloaded.

The hash is computed with the [`sha2`](https://crates.io/crates/sha2) crate,
which uses the SHA instructions of the CPU. Measured on an Apple M4 Pro with a
file of 1 GiB: 2,415 MiB per second. At that rate a file of 14 GiB takes about
6 seconds, and 1 TiB about 7 minutes.

### 13.7 Updating downloaded builds

`download` fetches every file at the commit that the catalogue records. A
publisher can change a repo after that. `sea-oracle update` finds the files of
the downloaded builds that are different on Hugging Face now, and fetches them
after the user confirms. Nothing is updated without this command.

The command works in these steps:

1. **Read the record** of the location (section 13.5). `--dir` or `--disk`
   gives another location than `~/.sea-oracle/models`.
2. **List each repo** with one request and without a token:
   `GET https://huggingface.co/api/models/{repo}?blobs=true`. The fields used
   are `sha`, which is the newest commit, `lastModified`, and for each entry
   of `siblings`: `rfilename`, `size`, `lfs.sha256` and `blobId`. The requests
   are sent one after the other. A redirect is followed: for a repo that
   moved to another id, Hugging Face answers HTTP 307 with the new address
   (measured on 2026-12-11 with `gpt2`, which is now
   `openai-community/gpt2`).
3. **Compare each recorded file by its hash**, and not by the commit. A
   commit that changes no file of a build is no change for that build.
   - A file with `lfs.sha256` is compared with the `sha256` of the record.
     The file on disk is not read.
   - For any other file Hugging Face publishes only the Git blob id. Git
     computes it as the SHA-1 of the text `blob`, the size and a zero byte,
     followed by the content
     ([Pro Git, "Git Objects"](https://git-scm.com/book/en/v2/Git-Internals-Git-Objects)).
     The command computes this id for the file on disk and compares it with
     `blobId`. A file that was edited on this machine therefore counts as
     changed.
   - A recorded file that is not on disk with its recorded size is
     `missing`, and not changed, as `download` and `verify` count it. It is
     left to `download`, which fetches it at the commit of the record. The
     exception is a file whose published SHA-256 differs from the record:
     it is changed, and `update` fetches it. A recorded file that is no
     longer in the repo is `removed` when it is on disk, and `missing` when
     it is not: the commit of the record still holds it. `download` fetches
     every file that the record holds for a build, also one that `update`
     added and the catalogue does not list.
4. **Find new files.** A listed file that is not in the record belongs to the
   build when its path without the shard suffix of section 11.9 equals that
   of a recorded file. For a build that is `whole repo`, every listed file
   that is no GGUF belongs to it too. A GGUF of another name is another
   quantisation, so another build, and is not added.
5. **Report each build** with one of the states below.
6. **Apply the memory rules again** to a changed build. The rules of section
   12.3 are applied to the size that the build has before and after the
   update. When the fit gets worse, the report says so. The machine is
   detected. The reserves and the context are those of the saved list when
   `analyse` made it for this machine, and the defaults otherwise.
7. **Fetch after the user confirms.** Each changed or new file is fetched at
   the newest commit into a file ending in `.part`. It takes the place of the
   old file only when it has the listed size, and the listed SHA-256 or, for
   a file without one, the listed Git blob id. The old file is not kept. The
   record is written after each file. Before the user is asked, the command
   stops when the location has too little free space, or when it is on a FAT
   file system and one of the files has 4 GiB or more (section 13.4). A new
   file is complete before the old one is removed, and the old one is
   removed before the next file is fetched. The space that is needed is
   therefore the largest sum, over the files in the order of the fetches, of
   the new file and the growth of the files before it, and not the sum of
   all new files: three changed files of 20 GiB each, of the same size as
   before, need 20 GiB. While it fetches, the command holds the lock of the
   location (section 13.4). The files come from Hugging Face over
   HTTPS, also for a build that `download` fetched by torrent: the record
   does not hold the source of a file, and `update` reads no torrent. When a
   replaced file has 32 MiB or more and a SHA-256, the torrent file of the
   repo is removed (section 13.11), because a torrent describes the files of
   one commit.

| State of a build | Meaning |
|---|---|
| `up to date` | Every file is the one on Hugging Face. |
| `changed` | At least one file has another content or is new. The line gives the number and size of the files to fetch, how the size of the build changes, and the day of the last change of the repo. |
| `incomplete` | No file is to fetch, and at least one recorded file is not on disk. This is the state after a download that did not finish. Run `sea-oracle download` for the build again. |
| `removed upstream` | No file is to fetch, no file is missing, and at least one file is no longer in the repo. Its local copy stays. |
| `not reachable` | The files of the repo could not be listed. |

Under a build, each file that is not the same has a line: `changed`, `new`,
or `removed`. A removed file keeps its local copy and its row in the record.
The missing files are counted and not listed, because an interrupted download
can leave many. `verify` lists them.

The command ends with exit code 1 when a file failed, a build was not
reachable, or a recorded file is not on disk with its recorded size. The
message names the `download` command, with `--dir`, that fetches it. It
first handles the builds that it can update. Without a terminal, it needs `--yes`.

An interrupted update leaves every file either old or new, and the record
names the one that is there. Run the command again to continue. A partial
file is continued, as in section 13.4.

What the command does not do:

- **It does not find a successor.** A newer model in another repo comes with
  a new version of the catalogue.
- **It does not add builds.** Another quantisation that the publisher added
  to the repo is not part of a downloaded build.
- **It does not follow a rename.** A file with a new name shows as removed.
  When a publisher splits a GGUF build into another number of shards, the
  new shards are new files and the old shards stay on disk.

Checked on 2026-12-11: the listing of a gated repo,
`orcarouter/Qwen4-35B-A3B-abliterated-GGUF`, answered 200 without a token,
and a repo that does not exist answered 401. For `README.md` of
`JonathanColetti/Qwen3.8-27B-Uncensored-GGUF`, the Git blob id computed on
this machine equalled `blobId`.

### 13.8 The Hugging Face token

No token is sent unless `--with-hf-token` is given. With that option the
command looks for the token in the order of the Hugging Face tools:

1. The environment variable `HF_TOKEN`.
2. The file named by `HF_TOKEN_PATH`.
3. The file `token` in `HF_HOME`, which defaults to `~/.cache/huggingface`.

When it finds none, it asks for the token and does not show what is typed.
Esc cancels, and Ctrl-C stops the command with exit code 130. It then asks
Hugging Face whether the token is accepted, and stops if it is not.
`curl` receives the token on its standard input and not on its command line,
so other users of the machine cannot read it from the process list. `curl`
sends it to `huggingface.co` only, and not to the host that a large file is
redirected to.

**Gated repos.** Hugging Face defines the term: "A model with access requests
enabled is called a gated model." A user who wants the files must be logged in
and must click "Agree and send request to access repo" on the repo page. By
default this shares the user's username and email address with the publisher.
Access is given at once, unless the publisher has set the repo to manual
approval. Source:
[Hugging Face, "Gated models"](https://huggingface.co/docs/hub/models-gated).

A gated repo therefore needs two things: access granted to the account on the
repo page, and `--with-hf-token`. Measured on 2026-12-11 with
`orcarouter/Qwen4-35B-A3B-abliterated-GGUF`: without a token, Hugging Face
answers 401. With a token that it accepts, for an account that has no access
to the repo, it answers 403. The command reports the two cases with different
messages. Each message names the page of the repo,
`https://huggingface.co/REPO`, where access is requested. The download plan
prints the same link under each gated repo. Four repos of the catalogue are
gated: they have `gated` in the `notes` column of `data/models.csv`.

### 13.9 The current likes

`data/models.csv` holds the likes and downloads of the day in its `data_date`
column. The selection screen shows the likes and the credibility of a model,
so `sea-oracle download` can refresh both numbers from Hugging Face while
the selection screen is open.

- **Request.** One request per model, without a token, also when
  `--with-hf-token` is given:
  `GET https://huggingface.co/api/models/{repo}?expand[]=likes&expand[]=downloadsAllTime`.
  All requests start together, and `curl` gives each one 10 seconds.
- **What changes.** The likes of a model, and its credibility, which is
  computed from the two fetched numbers with the rule of section 11.6.
  Nothing else changes. The files of a build, their commit and their SHA-256
  come from the catalogue only, and so do `essential` and `verified`. A wrong
  answer can change a number on the screen. It cannot change what is
  downloaded or which SHA-256 is accepted.
- **Saved numbers.** The answers are written to `~/.sea-oracle/likes.csv`, with
  the columns `model`, `likes` and `downloads_all_time`. Their age is the age
  of the file.
- **Source on the screen.** The screen names the source after the likes of a
  model: `(fetched 12 min ago)`, or `(list of 2026-12-11)` with the
  `data_date` of the row.
- **Where it applies.** Only the selection screen. A download with
  `--essential`, `--supported` or `--all` shows neither number and sends no
  such request. `sea-oracle analyse` sends none either: it orders the models
  with the numbers of `data/models.csv`.

The picker opens with the saved numbers, or the built-in ones when there is
no entry. A cache younger than an hour sends no request. Otherwise, a
background request replaces the old cache when at least one model was
answered. Models not in the refreshed cache use the built-in numbers. A
failed or cancelled refresh leaves the old cache untouched. A dry run
does not refresh the cache.

**Basis of the one hour.** Hugging Face allows an address without a login 500
API requests in a window of 5 minutes and answers 429 above that. Its page
says the value can change
([Hugging Face, "Hub Rate limits"](https://huggingface.co/docs/hub/rate-limits)).
One fetch is 93 requests, so a fetch on every run would use the allowance
after five runs. One hour is a choice: the counts move by a few likes within
a day.

Checked on 2026-12-11:

- All 93 repos answered 200 without a token, the four gated repos included.
- The answers carried `ratelimit-policy: "fixed window";"api";q=500;w=300`.
- A request with `If-None-Match` got the answer 304 and still used one of the
  500 requests, so a conditional request saves nothing.
- With all requests started together, the screen was drawn 0.5 seconds after
  the command started.
- Later on the day that `data/models.csv` was fetched, 41 of the 93 like
  counts had changed, and one model had moved from medium to high.

### 13.10 Limits

- **A matching hash is not a safety check.** It shows that the file is the
  one in the repo: at the recorded commit for `download`, and at the newest
  commit for `update`, which the catalogue never recorded. It says nothing
  about what the file does when an engine loads it. Section 10 covers that.
- **A small file is checked by size only when it is downloaded**, because
  Hugging Face publishes no SHA-256 for it. The record then holds the SHA-256
  of the downloaded file, so `verify` finds a later change of it.
- **Only the files of the build are fetched.** A GGUF build can have optional
  companion files in the same repo, such as a vision projector. They are not
  part of a build and are not downloaded.
- **One location per command.** Copies on several disks are not built.
- **The device check does not identify one machine.** Two machines with the
  same name, system and memory sizes pass as the same device.
- **`update` does not read a large file on disk.** It compares the SHA-256
  of the record with Hugging Face, and checks only that the file is there.
  `verify` compares the file with the record.
- **`update` works file by file and repo by repo.** It fetches every file
  alone, the small ones too, and lists the repos one after the other. One
  listing took about 0.4 seconds.
- **The memory check of `update` does not know the new lookup table.** It
  uses the table size of the catalogue. A build that the catalogue does not
  hold is not checked.
- **A partly answered fetch of the likes replaces the saved numbers.** The
  models without an answer then show the numbers of `data/models.csv` until
  the next fetch.
- **The likes of a large catalogue do not fit in one window.** A fetch is one
  request per model, and I found no request that takes a list of repos. A
  catalogue of more than 500 models needs more than one window of 5 minutes.
- **An essential model can show a live credibility of `low`.** The
  `essential` flag is set by hand under section 11.8 and is not computed
  again from live numbers.
- **`--disk` knows a disk only by its mount point.** It cannot tell an
  external disk from an internal one, or a disk image from a disk. A disk
  that is mounted in another folder, and a disk with a file system that the
  system mounts through FUSE under another type name, are not covered: the
  folder is then given with `--dir`, and the FAT check does not see a FAT
  disk that is not named `msdos` or `vfat`.
- **Not tested for `--disk`.** The list of disks of a Linux machine: the
  parser was tested with sample lines of `/proc/mounts`, and `df -P -k` and
  `/proc/mounts` were read in a container, but no disk was attached to a
  Linux machine. A complete download to an attached disk: the plan and the
  checks were run against an exFAT disk and a FAT32 disk image on macOS.
- **Not tested.** A download or an update from a gated repo with access. A
  change that a publisher made: for the tests of `update`, the files and the
  record were changed on the test machine. A refusal of the likes requests by
  Hugging Face: the fallback was tested with a stand-in for `curl`.

### 13.11 Torrent mirrors

A torrent is a second source for the large files of a build. It is used
first when there is one, and Hugging Face is the fallback.

**The source.** No model card of the catalogue names a torrent or a magnet
link: 89 of the 93 cards were read on 2026-12-11, and the other 4 are gated.
The torrents come from the index [pirateface.co](https://pirateface.co),
which the command asks each time a download starts. There is no list of
torrents in the catalogue.

**When the index is asked.** After the plan, the command prints a notice: it
names the index, and says that the index sees the address of the machine and
the names of the repos, and that peers see the address. The index is asked
only after that notice and after the user answered the question, or passed
`--yes`, or accepted the selection screen. `--dry-run` does not ask it, and
neither does a download that the user declines. The lines that say which
builds come by torrent are therefore printed after the question, and not in
the plan.

**The request.** One request for each repo, to the search path of the index:

```text
GET https://pirateface.co/s/ORG+NAME
```

The answer is plain text, with one line for each torrent that the search
finds: the repo, the size, the number of seeders and the magnet link. Up to
8 requests run at the same time, each with a limit of 10 seconds, and the
first request without an answer ends all of them. A repo without an answer
has no torrent.

`curl` writes each answer to its own file, in a folder that is made for one
lookup in the folder for temporary files and removed after it. On Linux that
folder is shared by all users. So the folder of a lookup is made with a call
that fails when the name exists, also as a link, and its name holds the
process id and the time in nanoseconds. A folder that another user made in
advance is therefore never written to, and when the folder cannot be made,
the lookup gives no torrent.

A line is kept when it lists the repo itself, or a copy of it (see below).
Of the lines that are kept, one torrent is taken: a torrent with a seeder
before one without, then the torrent under the id of the repo before a copy,
then the torrent with more seeders.

The `robots.txt` of the index disallows its `/api` paths for every client
and allows the rest (read on 2026-12-11). No request goes to `/api`.

**Copies.** A repo can be on the index only under another owner: a repo
with the same name that another account uploaded. Its torrent is used when
the repo itself has no torrent with a seeder, and the download plan names
it. The name is compared without the letter case. That such a repo holds the
same files is a guess from its name. A wrong guess costs time and cannot
change what is accepted: a file is fetched only when the torrent holds it
with the path and the size of the catalogue, and it gets its name only with
the SHA-256 of the catalogue.

**The file list comes from peers.** A magnet link holds the info-hash and
the trackers of a torrent, and not its file list. When a download starts,
the client asks the peers of the torrent for the list
([BEP 9](https://www.bittorrent.org/beps/bep_0009.html)), and waits up to 30
seconds. The library accepts a list only when it has the info-hash of the
magnet link. A file of a build is then found in the list by its path and
its size.

**Which repos.** Only a repo whose `license` in `data/models.csv` is
`apache-2.0` or `mit`, and that is not gated. Both licences allow
redistribution. A torrent of a gated repo would go around the access request
of its publisher. A repo that does not qualify is not named to the index.

**Which files.** Only a file of 32 MiB or more with a SHA-256 in the catalogue
or the record. A build has a line `by torrent` when the index lists a torrent
of its repo, or of a copy of it, with at least one seeder. Whether that
torrent holds the files of the build is known only when its file list has
arrived. The commit of the torrent is not compared: the SHA-256 decides.

**A torrent is only a transport.** The data of a torrent goes to the folder
`.torrents/PUBLISHER/NAME` of the download location, which is named after
the repo and not after the torrent. When the index lists another torrent of
the repo later, that torrent checks the data that is there against its own
piece hashes and continues it, and no folder of an old torrent is left
behind. A complete file is then
treated as a file that `curl` completed: it gets its name only when it has
the size and the SHA-256 of its transfer (section 13.4). The piece hashes of
the torrent are not what a file is accepted by, so an index, a peer or a
torrent with other data costs time and cannot change what is accepted.

**Fallback.** A file is fetched from Hugging Face as before in each of these
cases:

- The index does not answer, or lists no torrent of the repo with a seeder.
  The two are said apart: "could not be asked" is not "lists no torrent".
  After the index answered, the space check of the plan is made again, with
  the data of a torrent counted only for a build that a torrent delivers.
- No peer gives the file list in 30 seconds.
- The torrent does not hold a file with that path and size.
- The torrent delivers no byte for 30 seconds. A torrent that delivers
  slowly is not ended.
- The data does not have the SHA-256 of the transfer.

`--no-torrent` turns the torrents off.

**Resume.** An interrupted torrent leaves its data in `.torrents`. The next
run checks that data and continues. The folder of a repo is removed when the
files of the build are there.

**Text from the index and from peers.** The owner of a copy is printed. A
line of the index whose repo id holds a control character is not a torrent
of the repo, and the control characters in an error text of the torrent
client are replaced by spaces, so that neither can change what the terminal
shows. A file path with a control character is refused like a path that
leaves the location (section 13.4).

**Upload.** While a torrent downloads, the command uploads its pieces to
other peers. `--no-seed` turns that off. It opens no port for this.
`sea-oracle seed` uploads the builds that are on disk. It reads the record
of the location. It takes the torrent of a repo from the torrent file of
the location (see below). Only for a repo without that file, it asks the
index for the magnet link and peers for the file list, after it said that
the index sees the address. It seeds the files of a torrent when the torrent
holds them with the path and the size of the record, and all of them pass
the piece check of the torrent: one file that fails keeps the whole torrent
from being seeded, and the command says so. A build of a repo that allows a
torrent is named with its reason when none of its files of 32 MiB or more
with a SHA-256 is on disk, or when it has no such file. It opens a port for
peers and runs
until Ctrl-C or `--minutes`. It reads the files where they are, through a
storage that refuses every write, so it needs no hard links and no copy.

**The torrent file.** `LOCATION/publisher/name.torrent` holds the file list
of the torrent of a repo and the trackers of its magnet link, in the format
of a `.torrent` file.

- `download` writes it when at least one file from the torrent was accepted
  by its SHA-256.
- `seed` writes it when peers gave the file list and the files on disk pass
  the check, under the lock of the location, and only when the record still
  holds these files as they were checked: `update` may have replaced one
  and removed the torrent file meanwhile.
- `update` removes it when it replaces a file of the repo that has 32 MiB
  or more and a SHA-256, because the torrent describes the old file.
- The data is written under the name `name.torrent.part` and then renamed.
  An error while writing is ignored: the torrent is then asked for again.

With the file, `seed` sends no request to the index and waits for no peer.
It therefore also seeds a torrent that has no other peer online, and a
location that was moved to another machine.

**What others see.** The index learns the address of the user and the repos
that are asked for. Peers, the trackers of a magnet link and the DHT learn
the address and the torrent. No token is sent to any of them.

**The client** is the library [`librqbit`](https://crates.io/crates/librqbit)
9.1, in `crates/oracle-core/src/torrent`. It speaks BitTorrent v1, and it
reads the v1 part of a hybrid v1 and v2 torrent. It does not use the web
seed that the magnet links name. It saves no state: the session state and
the DHT state are turned off.

Measured on 2026-12-11:

- **Cover.** The search path was asked once for each of the 73 repos that
  qualify, and all 73 requests were answered. 71 repos had a torrent under
  their own id, and 43 of the 71 had a seeder. No id differed only in the
  letter case, and no repo had more than one torrent under its id. How many
  builds these torrents hold was not measured: that needs the file list of
  each torrent from its peers. In an earlier run 12 of the 73 requests got
  no answer.
- **Copies.** 3 of the 73 repos had a torrent of a copy. For 2 of them the
  repo itself had a torrent with a seeder. The third,
  `HauhauCS/Qwen3.6-35B-A3B-Uncensored-HauhauCS-Aggressive`, had no torrent
  under its id and four copies, one of them with a seeder:
  `Unrestricted/Qwen3.6-35B-A3B-Uncensored-HauhauCS-Aggressive`. Its file
  list held the `Q4_K_M` file of the catalogue with the same path and size.
  The file from Hugging Face, without its last 64 MiB, passed the piece
  check of that torrent. The rest came from its peers at 3 to 6 MiB per
  second, and the file had the SHA-256 of the catalogue. The other repo
  without a torrent under its id, `j4n4/Flux-35B-A3B-CyberAgent`, had no
  copy.
- **The torrent file.** After that download from the torrent of the copy,
  the location held the torrent file of the repo, with 27 KiB. `seed`
  started from it and seeded the file while the index could not be reached.
- **The index.** A single request took 0.8 to 3.8 seconds. Some requests got
  no answer in 10 seconds: 3 of 12 single requests, and 12 of the 76
  requests of one run with 8 at a time, which took 56 seconds.
- **The file list.** Peers gave it in about 1 second, in three runs with one
  torrent.
- **Speed.** With the torrent of
  `mradermacher/Ornith-1.5-9B-uncensored-GGUF` (5.2 GiB, 5 to 8 seeders on
  the index, 3 to 7 peers connected), the download ran at 0.1 to 10 MiB per
  second in eight runs. Hugging Face gave 31 to 35 MiB per second for the
  same file on the same connection.
- **Check.** A file that had all but its last 64 MiB from Hugging Face got
  the rest from peers and had the SHA-256 of the catalogue.
- **Size.** The program grew from 2.4 MiB to 15.2 MiB, and the lock file
  from 71 packages to 386. A build needs a C compiler, and the static Linux
  build needs the one for musl.

Limits:

- **A torrent can be much slower than Hugging Face, and it is still used
  first.** Only a torrent that delivers no byte for 30 seconds is left.
- **A torrent without a peer online cannot be used for a download.** Its
  file list comes from a peer. It can be seeded only when the location has
  its torrent file.
- **A build that came from Hugging Face has no torrent file** until `seed`
  once gets the file list from a peer.
- **A location holds one torrent file for a repo.** A later download of the
  repo from another torrent replaces it. `seed` does not remove a torrent
  file that the files on disk do not pass. The user deletes it to make
  `seed` ask the index again.
- **The torrent file is trusted as the record is.** It names the trackers
  that `seed` announces to. Only files of the location that pass the piece
  check of the torrent are uploaded, and no file is written.
- **One torrent of a repo is tried.** A build that this torrent does not
  hold comes from Hugging Face.
- **A copy is found by its name only.** A copy with another name is not
  found. A repo with the same name and other files costs the time until its
  file list arrives.
- **A file is matched by path and size before the download.** Other data
  under the same path and size is found only by the SHA-256 after the
  download, and the file is then fetched again from Hugging Face.
- **Data of a torrent is not used by the fallback.** A file that falls back
  starts again over HTTPS. The torrent data stays in `.torrents` until the
  build is complete.
- **The index is a third party, and the format of its answer is not
  specified.** A changed answer gives no torrent, and the download uses
  Hugging Face.
- **`seed` checks all its data at every start**, which reads each file once.
- **`update` does not use torrents.**
- **Tested between two clients on one machine only.** A test of the code
  seeds two files where they are from a torrent file, and a second client
  gets the file list and both files from it over the loopback address. It
  also covers a file that the torrent does not hold, and files with one
  changed byte, which are not seeded.
- **Not tested.** An upload to a peer on another machine: in three runs of
  `seed` of one minute no peer asked for data. The removal of a torrent
  file by `update`. A torrent whose peers give no file list.

### 13.12 The live screen of `download` and `seed`

On a terminal, `download` shows Transfer while it fetches files, and `seed`
shows Seed while it seeds. Both are views in `crates/oracle-tui`. They use
a compact branded title, and print received event lines in original order
when they close. The scrollable events view does not change the operation.

Transfer shows its phase, build and overall transfer progress. Seed says
what the torrent index will see before asking it, then opens its screen.
It shows session totals and, for the chosen torrent, the matching checked
files and live peers. Without `--minutes`, checked torrents can upload while
others prepare; totals stay live after detaching. With `--minutes`, uploads
start after preparation and are limited to the requested time. The screens
do not attribute torrent uploads to individual files. Numeric peer addresses
are hidden until the user reveals them and are never printed in the replayed
events or the shell summary.

| Key | Effect |
|---|---|
| `q` or Ctrl-C | Stop the command |
| `d` | Close the screen, continue the operation and print to the terminal |
| `v` | Toggle the scrollable events view |
| Tab / Shift-Tab | Switch Seed panes |
| `a` | Reveal or hide numeric Seed peer addresses |

**When there is a screen.** Input and output are terminals, `TERM` is not
`dumb`, the window is at least 50 columns and 14 rows, and neither `--no-tui`
nor `--plain` is given. The compact mark is omitted in narrow windows. The
size is read again for each drawing, at most ten times a second.

**Stop.** The terminal is in raw mode while the screen is open, so Ctrl-C is
read as a key and makes no signal. To stop, the screen closes, prints the
lines and `Stopped.`, and then runs `kill -INT 0`. That sends `SIGINT` to
every process of the process group, which is what the terminal does for
Ctrl-C without a screen ([POSIX, `kill`](https://pubs.opengroup.org/onlinepubs/9699919799/utilities/kill.html):
a process id of 0 means the process group of the caller). `download` and its
`curl` end as they do without a screen: a partial file stays and the next
run continues it. `seed` ends its session and exits with code 0 if seeding
has started, even if some torrents are still preparing. Before any torrent
starts seeding it exits with code 130, as `download` does. The signal
is sent with `sh -c 'kill -INT 0'`, because `kill` is built into the shell
and the program of that name is not on every system. When no shell can be
run, or the command still runs 10 seconds later, the program exits with code
130.

**A signal or a panic.** For SIGTERM and SIGHUP, as from `kill PID`, from
`timeout` or from a closed SSH session, the program first closes the screen,
puts the terminal back and prints the lines of the screen, stops the `curl`
processes that it started, and then ends as the signal asks. The signal
reached the program alone, and its `curl` would otherwise go on writing into
the location after the lock is released. A panic does the same before its message is printed, so
that the message is not lost with the alternate screen. The selection screen
and the token prompt put the terminal back in the same way. SIGINT is not
handled: on a screen, Ctrl-C is a key.

**Long lines.** A line of the summary that is wider than the window loses
its middle, so that its label and the end of its path stay. Other lines are
cut at the end.

**Detach.** The screen closes and the terminal is as before. The command
runs on in the same terminal, with the output of `--plain`. It is not moved
to the background.

**Colours.** The logo and the done part of the bar are cyan.
`--color never` and `NO_COLOR` give a screen without colours.

Checked on 2026-12-11 in a pseudo-terminal on macOS: the screen of
`download` with files from Hugging Face and from a torrent, a download to its
end, `q`, Ctrl-C, `d` followed by Ctrl-C, windows of 110 by 30, 80 by 20, 60
by 30 and 45 by 12, and the screen of `seed` with `q`. After each stop no
`curl` process was left.

Limits:

- **A stop needs a shell.** Without `sh` the program exits, and a `curl`
  process that runs then goes on until its file is complete. This holds for
  `q`, Ctrl-C, SIGTERM and SIGHUP.
- **Checked on 2026-12-11 in a pseudo-terminal on macOS:** SIGTERM and SIGHUP
  with the screen of `download` and with the selection screen open. Each
  time the alternate screen was left, the cursor was shown, echo and line
  input were on again, and the program ended by the signal. A panic with a
  screen open was not run.
- **The screen was not looked at in a real terminal program**, only as the
  text and the colour codes that the program wrote.
- **Detach does not free the terminal.** A command that must outlive its
  terminal is started with `--plain` in `tmux` or with `nohup`.
- **Not tested.** A change of the window size while the screen is open. The
  screen of `seed` with `--minutes` and with `d`. Linux.

### 13.13 Serving a downloaded model

Serving has its own engine registry, not the compatibility table of section
11.12. A regular `.gguf` file with GGUF magic uses llama.cpp; pass the first
shard of a split build and keep its lexical filename. A directory with
`config.json` and top-level `model*.safetensors` files uses MLX-LM. The
config needs a string `model_type` and cannot name custom model code. No
model is fetched, converted, selected from a saved analysis, or searched for.

- Managed [llama.cpp b13368](https://api.github.com/repos/ggml-org/llama.cpp/releases/tags/b13368)
  (source `7b923e60af99239b876f33c192b736623ab573cf`) covers macOS arm64 Metal
  and Linux x86-64 and arm64 CPU. It requires the upstream platform runtime.
  A trusted external executable can serve other configurations if its
  `--help` advertises the required flags.
- Managed [MLX-LM 0.32.2](https://github.com/ml-explore/mlx-lm/releases/tag/v0.32.2)
  uses native CPython 3.12 and Metal on macOS 15+ arm64. Only the configured
  alias and text chat are served. The adapter checks the Host, Origin,
  route and request framing before letting the compatible upstream server parse
  the body. It does not expose model selection, adapters or draft models.

Plain `--install` uses fixed, locally pinned artifact digests. Explicit
`--install latest` instead resolves the official stable GitHub release and
its binary build for llama.cpp, or the official PyPI release and its
compatible wheels for MLX-LM. This mode verifies upstream-provided SHA-256
digests and keeps resolved versions separate from the pinned channel.
The latest llama.cpp must advertise the flags of the requested launch, and
latest MLX-LM must pass the adapter compatibility check. There is no silent
fallback if the published release cannot be used.

Both channels stage on the destination filesystem, verify the artifacts and
native runtime, and publish the finished engine under the Oracle home.
An installation is reused only with its completion record and required
runtime files. Neither channel executes upstream install scripts or changes
system packages. Without `--install`, only llama.cpp can fall back to an
external executable on absolute `PATH` entries. A dry run reads validation
inputs and installation state only; it does not resolve latest online.

`serve` replaces its foreground process with the engine; the engine owns
the exit status and signals after startup. The default origin is loopback
HTTP. Direct Wi-Fi requires a specific RFC1918 address, TLS and private
API key and TLS key files. Tailscale HTTPS is configured by the operator
and proxies to authenticated llama.cpp on loopback HTTP. The proxy
preserves the incoming Host header, so the operator supplies the exact
HTTPS `.ts.net` origin with `--tailscale-url`. It does not permit a
wildcard or change the bind address. Neither LAN recipe supports MLX-LM.
llama.cpp launches do not use ambient user configuration and refuse a
system configuration that could change the launch policy. The engine
reads the validated API keys, not a subsequently rotated path. The
MLX-LM adapter limits connection count and request read time separately
from inference concurrency.
A llama.cpp context budget is total across slots, not a
measured usable capacity; client budgets are entered separately.

`serve local setup` plans local Claude Code, Pi or OMP changes without
contacting the server. After terminal approval, it locks, rechecks all
originals, stages the outputs and rechecks them again before publishing.
Existing files are exchanged atomically, keeping the displaced file and
its access controls for conflict checks and rollback. A failed or
interrupted batch restores prior settings when this does not discard
an independent edit; otherwise Oracle reports the retained recovery file.
This is not a multi-file transaction across crashes or power loss.
Existing different providers are not replaced. Only environment variable **names** are
written or shown. A provided Wi-Fi CA is used in the printed launch
wrappers, not installed as system trust. See the [serve guide](docs/serve.md)
for commands, options and limitations.

### 13.14 OS-managed serving jobs

`serve job` keeps private, versioned per-job definitions and uses the
user's launchd or systemd manager to start and supervise the server.
It does not run its own daemon. Saving a job does not start it or enable
login startup. Start and stop do not change login policy. Only an
explicit `enable` changes that policy, without requiring administrator
privileges or enabling a user manager before login.

A job records the validated launch settings and an exact version and
identity of the installed engine. Installation is only an approved
create or update action. Startup revalidates that identity and the
original serving restrictions, including credential files, without
resolving versions online, installing engines or downloading weights.
Keys are not stored in the service definition.

Bare `serve job` opens the dashboard on a terminal, or lists jobs with
`--no-tui` or nonterminal input/output. The dashboard operates on the same
native jobs as the line commands. An action applies only to the definition
selected when Actions opened. If it was removed, edited or replaced under
the same name, the action is refused; reopen Actions to review the current
job. Closing the dashboard leaves jobs running. It shows process state
separately from HTTP readiness and tails only the chosen job's logs.

Status comes from the supervisor, scoped to the recorded job identity.
An optional bounded `/health` request checks the validated backend
origin separately, without credentials, proxies or redirects. Neither
an active process nor a successful health response proves inference
works. An unknown, unreachable or independently changed service
definition is not treated as an owned stopped job. See the
[job guide](docs/serve-jobs.md) for lifecycle, recovery and log limits.

