/** The Buwiz wordmark, in the current theme's green, with the product's name beside it. */
export function BuwizLogo({ product }: { product: 'Books' | 'Forms' }) {
    return (
        <span className="buwiz-logo">
            <span className="buwiz-wordmark" role="img" aria-label="Buwiz" />
            <span>{product}</span>
        </span>
    );
}
