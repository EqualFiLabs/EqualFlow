# leanSPHINCS reference inputs

The public interoperability vectors under `c4474ed4` are the unmodified `tests/cryptography/sphincs` tree of [EthLib](https://github.com/ethereum/EthLib/tree/c4474ed422d83b6b735ef802ee43960abe1b788f/tests/cryptography/sphincs), licensed under CC0. The SHA-256 manifest is upstream's. The 4 key generation, 5 signing and 26 verification cases distinguish rejected input lengths (null) from a well-formed invalid signature (false).

`legacy.json` contains the public key, message and signature from the valid `verify_valid_known_answer` case in [the earlier layered implementation](https://github.com/nconsigny/SPHINCs-/blob/61b63f1aa07c630747db080f65fc5f9e23141d2d/test/fixtures/leansphincs-layered-ethlib.json), under MIT. That implementation accepts the tuple under EthLib PR 152 revision aa99d5fcfd84e51e337383c477c48f4fba290e00. The draft-pinned scheme rejects it.
