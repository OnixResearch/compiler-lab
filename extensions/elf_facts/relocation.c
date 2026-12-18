/* Original Compiler Lab diagnostic fixture. Retain this file as an ELF object. */
extern unsigned long long clab_provider(unsigned long long value);

unsigned long long (*clab_provider_address)(unsigned long long) = clab_provider;

unsigned long long clab_relocation_probe(unsigned long long value)
{
    return clab_provider(value) + 7;
}
