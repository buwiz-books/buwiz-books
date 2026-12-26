# Statement benchmark

Reads the documents in `corpus/` with the models of a config file and scores the result against `corpus/manifest.json`.

```sh
laravel benchmark:statement-extraction benchmark/config.example.json
```

The config names the environment variable with the key of each provider. A run calls the real provider and costs money, up
to `max_cost_usd`. The reports go to `benchmark/results/`, which is not in git.

## Input modes

| Mode | What it measures |
|---|---|
| `production` | What a statement upload does: one page picture for each request, with the prompt, the schema and the token limit of the app, and the same assembly of the pages. Use it to choose a model for the app or to judge a change of the prompt. |
| `direct_pdf` | The whole PDF in one request, with the prompt of the benchmark |
| `rendered_png` | One page picture for each request, with the prompt of the benchmark |
| `text_assisted_rendered` | Like `rendered_png`, plus the text layer of the page |

The `production` mode has no copy of the prompt: it calls the function that the app calls, and each record names the
version of that prompt. The app knows fewer kinds of documents than the corpus, so a kind that covers the expected class
counts as right. The mode does not use the text layer, so the boxes are those of the model.

## Baseline

There is no stored baseline yet. It needs a run with a real key.
