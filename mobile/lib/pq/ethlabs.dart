part of 'transfer.dart';

/// A rotated owner key alone cannot predict the original CREATE2 address.
class EthlabsAccount extends Account {
  final String owner;
  EthlabsAccount(String address, this.owner)
      : super._(EthereumAddress.fromHex(address).hex.toLowerCase(), '', '');
}

/// Prague side-by-side profile. Pins include the immutable addresses in the
/// local implementation build. Recheck them before using another deployment.
class EthlabsTransfer extends Transfer {
  EthlabsTransfer(super.chain, super.bundler);
  static const _proxy =
      '51bac4602e0de517ef08eafd1a7794220795a399efccbe313b2aaefc5591a108';
  static const _impl =
      'aec518ffd152d0f4ea029eaebea1c19352ac3ca57b025a4ce26051c71702e32b';
  static const _proof =
      '6a913a616e39866f56a6ee39617c931300be99ad962c920bc32e7b1e130d6b82';
  static const _slot =
      '0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc';

  @override
  String get _signaturePrefix => '00';
  @override
  String _transferData(String recipient, BigInt amount) =>
      '${_selector('execute(address,uint256,bytes)')}${_addr(recipient)}${word(amount)}${word(BigInt.from(96))}${word(BigInt.zero)}';

  @override
  Future<Map<String, String>> _fees() async {
    final block = await chain('eth_getBlockByNumber', ['latest', false]);
    final base = BigInt.parse(block['baseFeePerGas']);
    final tip = BigInt.parse(await chain('eth_maxPriorityFeePerGas', []));
    return {
      'maxFeePerGas': _qty(base * BigInt.two + tip),
      'maxPriorityFeePerGas': _qty(tip)
    };
  }

  @override
  Future<void> checkAccount(Account account) async {
    if (account is! EthlabsAccount ||
        BigInt.parse(await chain('eth_chainId', [])) !=
            BigInt.from(localChain)) {
      throw StateError('Incorrect Ethlabs account or local network.');
    }
    final block = await chain('eth_blockNumber', []) as String;
    Future<String> codeHash(String addr) async =>
        _hash(await chain('eth_getCode', [addr, block]));
    Future<String> read(String method) async => await chain('eth_call', [
          {'to': account.address, 'data': _selector(method)},
          block
        ]) as String;
    String addressWord(String encoded) {
      if (!RegExp(r'^0x0{24}[a-fA-F0-9]{40}$').hasMatch(encoded)) {
        throw StateError('Invalid contract address.');
      }
      return '0x${encoded.substring(26)}';
    }

    if (await codeHash(account.address) != _proxy ||
        await codeHash(addressWord(await chain(
                'eth_getStorageAt', [account.address, _slot, block]))) !=
            _impl ||
        await codeHash(addressWord(await read('proofVerifier()'))) != _proof) {
      throw const GasQuoteException(
          'This address does not match the pinned local Ethlabs wallet.');
    }
    if (await read('owner()') != account.owner ||
        BigInt.parse(await read('recoveryKey()')) != BigInt.zero) {
      throw const GasQuoteException(
          'Check the active owner phrase and that ECDSA recovery is disabled.');
    }
  }
}
