class CHero extends CActor
{
	private var strength : float;	default strength = 1.0;

	event OnSpawned( data : SData )
	{
		var i : int;
		var cape : name;

		super.OnSpawned( data );
		strength = 5;
		WearCape();
	}

	public function Hit( target : CActor ) : float
	{
		var damage : float;

		damage = strength * 3.0;
		target.Drain( damage, 'Hit' );

		return damage;
	}
}
