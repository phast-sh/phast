<?php

// Prints what the loader tells a framework about itself: its prefixes and fallback
// directories, and where it sits among the registered loaders.

use Composer\Autoload\ClassLoader;

$loader = require 'vendor/autoload.php';

// Paths relative to the project, so the output is the same on every machine.
$root  = realpath(getcwd()) . '/';
$rel   = fn (string $path): string => str_replace($root, '', realpath($path) ?: $path);
$dirs  = fn (array $paths): array => array_map($rel, $paths);
$print = fn (string $label, mixed $value) => print($label . ': ' . json_encode($value, JSON_UNESCAPED_SLASHES) . PHP_EOL);
$keys  = fn (): array => array_map($rel, array_keys(ClassLoader::getRegisteredLoaders()));

$print('psr-4 prefixes', array_map($dirs, $loader->getPrefixesPsr4()));
$print('psr-4 fallback', $dirs($loader->getFallbackDirsPsr4()));
$print('psr-0 prefixes', array_map($dirs, $loader->getPrefixes()));
$print('psr-0 fallback', $dirs($loader->getFallbackDirs()));
$print('use include path', $loader->getUseIncludePath());
$print('apcu prefix', $loader->getApcuPrefix());

// The directories it reports are the ones it loads from.
$print('fallback classes', [
    class_exists('Feed'),
    class_exists('Acme_Legacy_Slug'),
]);

$registered = ClassLoader::getRegisteredLoaders();

$print('registered', $keys());
$print('returned first', current($registered) === $loader);

$appended = new ClassLoader('/elsewhere/vendor');
$appended->register();
$print('appended', $keys());

$prepended = new ClassLoader('/first/vendor');
$prepended->register(true);
$print('prepended', $keys());

$loader->unregister();
$print('unregistered', $keys());

// A loader with no vendor directory loads classes, but isn't listed.
(new ClassLoader())->register();
$print('without a dir', $keys());
