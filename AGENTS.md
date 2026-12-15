# Regras do projeto Tarve

## Se podemos medir, podemos diminuir o custo
- Todo custo mensurável (tempo, CPU, GPU, memória, tamanho) é candidato a redução: nenhum custo medido é aceito como fixo sem investigar de onde ele vem.
- Otimização parte de medição: meça antes, reduza o que a medição aponta e comprove o ganho medindo depois.

## Performance não regride
- Nenhuma mudança pode piorar a performance: runtime, startup, primeira abertura, CPU, GPU ou memória.
- Tamanho de binário, simplicidade ou conveniência nunca justificam uma regressão. Uma otimização de tamanho só entra com custo de performance zero, comprovado por benchmark (`bun run bench`, `bun run bench:reconcile`, `bun run bench:compare`) antes e depois da mudança.
- Rejeitados por esta regra: `opt-level = "s"`/`"z"` no `[profile.release]` de `native/Cargo.toml`; trocar o gzip das DLLs embutidas no executável txiki.js por brotli/zstd decodificado em JS (`packages/core/txiki/prelude.ts`), que deixaria a primeira abertura mais lenta.

## Paridade de runtimes
- O que funciona no Bun deve funcionar igual em Node.js e txiki.js/QuickJS, salvo recurso realmente não suportado; sem shims ad hoc, skips silenciosos ou branches falsos.
