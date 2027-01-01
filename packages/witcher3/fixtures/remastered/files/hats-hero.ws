class CHero extends CActor
{
	private var strength : float;	default strength = 1.0;

	event OnSpawned( data : SData )
	{
		var i, hats : int;

		super.OnSpawned( data );
		strength = 50;
	}

	// Hats go on heads.
	public function WearHat() : bool
	{
		return true;
	}

	public function Hit( target : CActor ) : float
	{
		var damage : float;

		damage = strength * 2.0;
		target.Drain( damage, 'Hit' );

		return damage;
	}
}
