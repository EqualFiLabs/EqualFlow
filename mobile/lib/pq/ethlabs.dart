part of 'transfer.dart';

const ethlabsReleaseAsset = 'assets/ethlabs-release.json';

class EthlabsRelease {
  final String factory;
  final String factoryHash;
  final String proofVerifier;
  final String proofHash;
  final String implementationHash;
  final String proxyHash;

  EthlabsRelease(String json)
      : this._(jsonDecode(json) as Map<String, dynamic>);

  EthlabsRelease._(Map<String, dynamic> record)
      : factory = record['factory']['address'] as String,
        factoryHash = record['factory']['runtimeKeccak'] as String,
        proofVerifier = record['proofVerifier']['address'] as String,
        proofHash = record['proofVerifier']['runtimeKeccak'] as String,
        implementationHash = record['implementationRuntimeKeccak'] as String,
        proxyHash = record['proxyRuntimeKeccak'] as String {
    if (record['chainId'] != localChain || record['entryPoint'] != entryPoint) {
      throw StateError('Incorrect Ethlabs release network.');
    }
  }
}

class EthlabsAccount extends Account {
  final String owner;
  EthlabsAccount._(
      String address, this.owner, String factory, String factoryData)
      : super._(EthereumAddress.fromHex(address).hex.toLowerCase(), factory,
            factoryData);
}

class EthlabsTransfer extends Transfer {
  final EthlabsRelease release;
  EthlabsTransfer(super.chain, super.bundler, this.release);

  static const _slot =
      '0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc';

  @override
  String get _signaturePrefix => '00';
  @override
  String _transferData(String recipient, BigInt amount) =>
      '${_selector('execute(address,uint256,bytes)')}${_addr(recipient)}${word(amount)}${word(BigInt.from(96))}${word(BigInt.zero)}';

  String _rotationData(String address, String owner) {
    final inner =
        '${_selector('rotateOwnerKey(bytes32)')}${owner.substring(2)}';
    return '${_selector('execute(address,uint256,bytes)')}${_addr(address)}'
        '${word(BigInt.zero)}${word(BigInt.from(96))}${word(BigInt.from(36))}'
        '${inner.substring(2).padRight(128, '0')}';
  }

  Future<Operation> prepareRotation(EthlabsAccount account, String owner) {
    if (!RegExp(r'^0x[0-9a-f]{64}$').hasMatch(owner) ||
        BigInt.parse(owner).bitLength <= 160 ||
        owner == account.owner) {
      throw const FormatException('Invalid replacement public key.');
    }
    return _prepareOperation(account, _rotationData(account.address, owner),
        requireDeployed: true);
  }

  bool matchesRotation(Operation operation, String owner) {
    final sender = operation.fields['sender']!;
    return !operation.fields.containsKey('factory') &&
        operation.fields['callData'] == _rotationData(sender, owner);
  }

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

  Future<String> _localBlock([String? atBlock]) async {
    if (BigInt.parse(await chain('eth_chainId', [])) !=
        BigInt.from(localChain)) {
      throw StateError('Incorrect Ethlabs local network.');
    }
    return atBlock ?? await chain('eth_blockNumber', []) as String;
  }

  Future<String> _code(String address, String block) async =>
      await chain('eth_getCode', [address, block]) as String;
  Future<String> _read(String address, String data, String block) async =>
      await chain('eth_call', [
        {'to': address, 'data': data},
        block
      ]) as String;

  String _addressWord(String encoded) {
    if (!RegExp(r'^0x0{24}[a-fA-F0-9]{40}$').hasMatch(encoded)) {
      throw StateError('Invalid contract address.');
    }
    return '0x${encoded.substring(26).toLowerCase()}';
  }

  Future<void> _checkImplementation(String address, String block) async {
    final codeHash = '0x${_hash(await _code(address, block))}';
    if (codeHash != release.implementationHash ||
        _addressWord(
                await _read(address, _selector('proofVerifier()'), block)) !=
            release.proofVerifier ||
        '0x${_hash(await _code(release.proofVerifier, block))}' !=
            release.proofHash) {
      throw const GasQuoteException(
          'The Ethlabs implementation or verifier does not match this release.');
    }
  }

  Future<String> _predict(String args, String block) async {
    final factory = release.factory;
    if ('0x${_hash(await _code(factory, block))}' != release.factoryHash) {
      throw const GasQuoteException(
          'The Ethlabs factory does not match this release.');
    }
    final implementation = _addressWord(
        await _read(factory, _selector('accountImplementation()'), block));
    await _checkImplementation(implementation, block);
    return _addressWord(await _read(factory,
        '${_selector('getAddress(bytes32,address,uint256)')}$args', block));
  }

  /// A rotated owner key needs the original address. A fresh key can derive
  /// its salt-zero, recovery-disabled account from the pinned factory.
  Future<EthlabsAccount> open(String owner,
      {String? originalAddress, String? atBlock}) async {
    final args = '${owner.substring(2)}${'0' * 128}';
    final address =
        originalAddress ?? await _predict(args, await _localBlock(atBlock));
    final account = EthlabsAccount._(address, owner, release.factory,
        '${_selector('createAccount(bytes32,address,uint256)')}$args');
    await checkAccount(account, atBlock: atBlock);
    return account;
  }

  @override
  Future<void> checkAccount(Account account, {String? atBlock}) async {
    if (account is! EthlabsAccount) {
      throw StateError('Expected an Ethlabs account.');
    }
    final block = await _localBlock(atBlock);
    final code = await _code(account.address, block);
    if (code == '0x') {
      if (await _predict(account.factoryData.substring(10), block) !=
          account.address) {
        throw const GasQuoteException(
            'This address is undeployed and does not match the phrase.');
      }
      return;
    }
    if ('0x${_hash(code)}' != release.proxyHash) {
      throw const GasQuoteException(
          'This address does not match the pinned Ethlabs proxy.');
    }
    final implementation = _addressWord(
        await chain('eth_getStorageAt', [account.address, _slot, block]));
    await _checkImplementation(implementation, block);
    if (await _read(account.address, _selector('owner()'), block) !=
            account.owner ||
        BigInt.parse(await _read(
                account.address, _selector('recoveryKey()'), block)) !=
            BigInt.zero) {
      throw const GasQuoteException(
          'Check the active owner phrase and that ECDSA recovery is disabled.');
    }
  }
}
